//! The agent loop: builds the request from a stored conversation, streams the reply from
//! llama-server (OpenAI format), runs MCP tool calls (asking first when the policy says so) and
//! loops until the model answers without tools.
use crate::mcp::McpHost;
use crate::model::*;
use crate::server::{ServerControl, endpoint_url};
use crate::store::Store;
use anyhow::{anyhow, Context};
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

pub type Emit = Arc<dyn Fn(ChatEvent) + Send + Sync>;

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum ChatEvent {
    /// A new assistant message was added (empty steps).
    TurnStart { conv_id: String, message: Message },
    /// What the turn is doing now: "server" | "reading" | "thinking" | "writing" | "tool".
    Phase { conv_id: String, msg_id: String, phase: String },
    ThinkingDelta { conv_id: String, msg_id: String, text: String },
    TextDelta { conv_id: String, msg_id: String, text: String },
    /// A tool step was created or changed (status, result).
    Tool { conv_id: String, msg_id: String, step: Step },
    /// The finished message, as saved. Also sent after a stop or an error.
    TurnEnd { conv_id: String, message: Message, title: String },
    /// The turn could not start (e.g. the chat could not be read or saved).
    Failed { conv_id: String, error: String },
}

pub struct ChatEngine {
    server: Arc<ServerControl>,
    mcp: Arc<McpHost>,
    store: Arc<Store>,
    emit: Emit,
    http: reqwest::Client,
    running: Mutex<HashMap<String, CancellationToken>>,
    approvals: Mutex<HashMap<String, oneshot::Sender<String>>>,
    /// Chats waiting for the user to answer a tool approval: they don't keep the server busy.
    waiting: Mutex<std::collections::HashSet<String>>,
}

/// One streamed model call, accumulated.
#[derive(Default)]
struct CallResult {
    tool_calls: Vec<PendingCall>,
    finish_reason: Option<String>,
    timings: Option<Value>,
    usage: Option<Value>,
}

#[derive(Default, Clone)]
struct PendingCall {
    id: String,
    name: String,
    args: String,
}

/// Coalesces deltas so the UI gets ~30 updates a second instead of one per token.
struct Flusher {
    kind: &'static str,
    buf: String,
    last: Instant,
}

impl ChatEngine {
    pub fn new(server: Arc<ServerControl>, mcp: Arc<McpHost>, store: Arc<Store>, emit: Emit) -> Arc<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_default();
        Arc::new(ChatEngine {
            server,
            mcp,
            store,
            emit,
            http,
            running: Mutex::new(HashMap::new()),
            approvals: Mutex::new(HashMap::new()),
            waiting: Mutex::new(Default::default()),
        })
    }

    pub fn running_ids(&self) -> Vec<String> {
        self.running.lock().map(|m| m.keys().cloned().collect()).unwrap_or_default()
    }

    pub fn stop(&self, conv_id: &str) {
        if let Ok(m) = self.running.lock()
            && let Some(t) = m.get(conv_id) {
                t.cancel();
            }
    }

    pub fn stop_all(&self) {
        if let Ok(m) = self.running.lock() {
            m.values().for_each(|t| t.cancel());
        }
    }

    /// decision: "once" | "always" | "deny"
    pub fn answer_approval(&self, call_id: &str, decision: &str) {
        let tx = self.approvals.lock().ok().and_then(|mut m| m.remove(call_id));
        if let Some(tx) = tx {
            let _ = tx.send(decision.to_string());
        }
    }

    /// Runs one assistant turn for the conversation, whose last message must be the user's.
    /// Returns when the turn is finished, stopped or failed (all reported through events).
    pub async fn run_turn(self: &Arc<Self>, conv_id: String) -> anyhow::Result<()> {
        let token = CancellationToken::new();
        {
            let mut m = self.running.lock().map_err(|_| anyhow!("lock poisoned"))?;
            if m.contains_key(&conv_id) {
                return Err(anyhow!("This chat is already answering"));
            }
            m.insert(conv_id.clone(), token.clone());
        }
        self.update_busy();
        let result = self.turn(&conv_id, &token).await;
        if let Ok(mut m) = self.running.lock() {
            m.remove(&conv_id);
        }
        self.update_busy();
        self.server.touch();
        if let Err(err) = &result {
            (self.emit)(ChatEvent::Failed { conv_id: conv_id.clone(), error: format!("{err:#}") });
        }
        result
    }

    /// The server counts as busy while any chat is streaming or running a tool, but not while a chat
    /// only waits for an approval, so an unanswered prompt can't keep the model loaded forever.
    fn update_busy(&self) {
        let waiting = self.waiting.lock().map(|w| w.clone()).unwrap_or_default();
        let busy = self.running.lock().map(|m| m.keys().any(|id| !waiting.contains(id))).unwrap_or(false);
        self.server.set_busy(busy);
    }

    async fn turn(self: &Arc<Self>, conv_id: &str, token: &CancellationToken) -> anyhow::Result<()> {
        let settings = self.store.settings();
        let mut conv = self.store.get_conversation(conv_id)?;
        if !matches!(conv.messages.last(), Some(Message::User(_))) {
            return Err(anyhow!("Nothing to answer: the last message is not yours"));
        }
        if conv.title.trim().is_empty() {
            conv.title = title_from(&conv);
        }
        if conv.provider_id.is_empty() && conv.model.is_empty() {
            conv.provider_id = settings.default_provider.clone();
            conv.model = settings.default_model.clone();
        } else if conv.model.is_empty() {
            conv.model = settings.default_model.clone();
        }
        let mut msg = AssistantMsg { id: new_id(), model: conv.model.clone(), at: now_ms(), ..Default::default() };
        conv.messages.push(Message::Assistant(msg.clone()));
        conv.updated_at = now_ms();
        self.store.save_conversation(&conv)?;
        (self.emit)(ChatEvent::TurnStart { conv_id: conv_id.into(), message: Message::Assistant(msg.clone()) });

        if let Err(e) = self.turn_body(&mut conv, &mut msg, &settings, token).await
            && !token.is_cancelled() {
                msg.error = Some(format!("{e:#}"));
            }
        if token.is_cancelled() {
            msg.stopped = true;
            for s in msg.steps.iter_mut() {
                if let Step::Tool(t) = s
                    && matches!(t.status.as_str(), "pending" | "approval" | "running") {
                        t.status = "error".into();
                        t.is_error = true;
                        t.result = Some("Stopped".into());
                    }
            }
        }
        self.finish(&mut conv, &msg);
        Ok(())
    }

    fn finish(&self, conv: &mut Conversation, msg: &AssistantMsg) {
        self.save_progress(conv, msg);
        (self.emit)(ChatEvent::TurnEnd {
            conv_id: conv.id.clone(),
            message: Message::Assistant(msg.clone()),
            title: conv.title.clone(),
        });
    }

    /// Writes the reply into the stored conversation. Only the messages come from this turn: title,
    /// star, project, model and connectors keep whatever the UI saved meanwhile, and a chat deleted
    /// during the turn is not brought back.
    fn save_progress(&self, conv: &mut Conversation, msg: &AssistantMsg) {
        if let Some(Message::Assistant(last)) = conv.messages.last_mut()
            && last.id == msg.id
        {
            *last = msg.clone();
        }
        if !self.store.list_conversations().iter().any(|c| c.id == conv.id) {
            return;
        }
        let mut out = match self.store.get_conversation(&conv.id) {
            Ok(mut stored) => {
                stored.messages = conv.messages.clone();
                if stored.provider_id.is_empty() {
                    stored.provider_id = conv.provider_id.clone();
                }
                if stored.title.trim().is_empty() {
                    stored.title = conv.title.clone();
                }
                conv.title = stored.title.clone();
                stored
            }
            Err(_) => conv.clone(),
        };
        out.updated_at = now_ms();
        if let Err(e) = self.store.save_conversation(&out) {
            eprintln!("lumen: saving conversation {} failed: {e:#}", conv.id);
        }
    }

    fn phase(&self, conv_id: &str, msg_id: &str, phase: &str) {
        (self.emit)(ChatEvent::Phase { conv_id: conv_id.into(), msg_id: msg_id.into(), phase: phase.into() });
    }

    async fn turn_body(
        self: &Arc<Self>,
        conv: &mut Conversation,
        msg: &mut AssistantMsg,
        settings: &Settings,
        token: &CancellationToken,
    ) -> anyhow::Result<()> {
        let conv_id = conv.id.clone();
        let route = crate::providers::resolve_provider_route(
            settings,
            &self.server.local_catalog(),
            &conv.provider_id,
            &conv.model,
        )?;
        if conv.provider_id.is_empty() {
            conv.provider_id = route.provider_id.clone();
        }
        let is_external = route.is_external;
        let info = if is_external {
            settings
                .providers
                .iter()
                .find(|p| p.id == route.provider_id)
                .and_then(|p| p.models.iter().find(|m| m.id == conv.model))
                .cloned()
        } else {
            self.server.local_catalog().into_iter().find(|m| m.id == conv.model)
        };

        let effort_style = info.as_ref().map(|i| i.effort_style.clone()).unwrap_or_default();

        let projects = self.store.list_projects();
        let project = conv.project_id.as_ref().and_then(|pid| projects.iter().find(|p| &p.id == pid));
        let tools = self.mcp.tools_for_model(&conv.mcp_off);
        let system = system_prompt(settings, project, !tools.is_empty());

        let mut totals = Totals::default();
        let max_steps = settings.max_tool_steps.max(1);
        for round in 0..max_steps {
            if token.is_cancelled() {
                return Err(anyhow!("cancelled"));
            }
            let status = if is_external {
                if conv.model.trim().is_empty() {
                    return Err(anyhow!(
                        "No model selected for {}. Pick a model in the composer or Settings → Models & server.",
                        route.provider_name
                    ));
                }
                ServerStatus {
                    vision: true,
                    alias: Some(conv.model.clone()),
                    ..Default::default()
                }
            } else {
                self.ensure_local_model(&conv_id, &msg.id, &conv.model, info.as_ref(), settings.auto_start_server, token).await?
            };
            let alias = if is_external {
                conv.model.clone()
            } else {
                status.alias.clone().or_else(|| info.as_ref().map(|i| i.alias.clone())).unwrap_or_default()
            };
            let messages = build_messages(&system, &conv.messages[..conv.messages.len() - 1], msg, status.vision);
            let mut body = json!({
                "model": alias,
                "messages": messages,
                "stream": true,
                "stream_options": { "include_usage": true },
            });
            if !is_external {
                body["cache_prompt"] = json!(true);
                if let Some(kw) = effort_kwargs(&effort_style, if conv.effort.is_empty() { &settings.default_effort } else { &conv.effort }) {
                    body["chat_template_kwargs"] = kw;
                }
            }
            if !tools.is_empty() {
                body["tools"] = Value::Array(tools.clone());
            }
            if let Some(t) = settings.temperature {
                body["temperature"] = json!(t);
            }

            self.phase(&conv_id, &msg.id, "reading");
            self.server.touch();
            let call = self.stream_call(&conv_id, msg, &body, &route, token).await?;
            totals.add(&call);
            msg.stats = Some(totals.stats());

            if call.tool_calls.is_empty() {
                if call.finish_reason.as_deref() == Some("length") {
                    msg.error = Some("The reply hit the length limit.".into());
                }
                return Ok(());
            }
            if round + 1 == max_steps {
                msg.error = Some(format!("Stopped after {max_steps} model calls (Settings > Model > tool steps)."));
            }
            for pc in call.tool_calls {
                self.run_tool(conv, msg, pc, token).await?;
            }
            self.save_progress(conv, msg);
            if round + 1 == max_steps {
                return Ok(());
            }
        }
        Ok(())
    }

    /// Makes sure the conversation's local model is serving, starting (or switching to) it when allowed.
    async fn ensure_local_model(
        &self,
        conv_id: &str,
        msg_id: &str,
        model: &str,
        info: Option<&ModelInfo>,
        auto_start_server: bool,
        token: &CancellationToken,
    ) -> anyhow::Result<ServerStatus> {
        let status = self.server.status();
        let ready_here = status.state == "ready" && (info.is_none() || status.model_id.as_deref() == Some(model));
        if ready_here {
            return Ok(status);
        }
        let Some(info) = info else {
            return Err(anyhow!("No model selected. Pick or configure a model in Settings → Models & server."));
        };
        if !auto_start_server && status.state != "starting" {
            return Err(anyhow!("The model server is not running. Start {} from the model menu.", info.name));
        }
        self.phase(conv_id, msg_id, "server");
        tokio::select! {
            r = self.server.ensure_running(&info.id, Duration::from_secs(240)) => { r?; }
            _ = token.cancelled() => return Err(anyhow!("cancelled")),
        }
        Ok(self.server.status())
    }

    async fn run_tool(
        self: &Arc<Self>,
        conv: &mut Conversation,
        msg: &mut AssistantMsg,
        pc: PendingCall,
        token: &CancellationToken,
    ) -> anyhow::Result<()> {
        let conv_id = conv.id.clone();
        let resolved = self.mcp.resolve(&pc.name);
        let mut step = ToolStep {
            id: if pc.id.is_empty() { format!("call_{}", new_id()) } else { pc.id.clone() },
            name: pc.name.clone(),
            server: resolved.as_ref().map(|r| r.server.clone()).unwrap_or_default(),
            tool: resolved.as_ref().map(|r| r.tool.clone()).unwrap_or_else(|| pc.name.clone()),
            args: pc.args.clone(),
            status: "pending".into(),
            ..Default::default()
        };
        let idx = msg.steps.len();
        msg.steps.push(Step::Tool(step.clone()));
        let emit_step = |msg: &mut AssistantMsg, step: &ToolStep| {
            msg.steps[idx] = Step::Tool(step.clone());
            (self.emit)(ChatEvent::Tool { conv_id: conv_id.clone(), msg_id: msg.id.clone(), step: Step::Tool(step.clone()) });
        };
        emit_step(msg, &step);
        self.phase(&conv_id, &msg.id, "tool");

        let Some(resolved) = resolved else {
            step.status = "error".into();
            step.is_error = true;
            step.result = Some(format!("Unknown tool '{}'. It may belong to a connector that is switched off.", pc.name));
            emit_step(msg, &step);
            return Ok(());
        };
        let args: Value = if pc.args.trim().is_empty() {
            json!({})
        } else {
            match serde_json::from_str(&pc.args) {
                Ok(v) => v,
                Err(e) => {
                    step.status = "error".into();
                    step.is_error = true;
                    step.result = Some(format!("The arguments were not valid JSON ({e}). Call the tool again with valid JSON."));
                    emit_step(msg, &step);
                    return Ok(());
                }
            }
        };

        if resolved.policy == "ask" {
            step.status = "approval".into();
            emit_step(msg, &step);
            let (tx, rx) = oneshot::channel();
            if let Ok(mut m) = self.approvals.lock() {
                m.insert(step.id.clone(), tx);
            }
            if let Ok(mut w) = self.waiting.lock() {
                w.insert(conv_id.clone());
            }
            self.update_busy();
            let decision = tokio::select! {
                d = rx => Some(d.unwrap_or_else(|_| "deny".into())),
                _ = token.cancelled() => None,
            };
            if let Ok(mut w) = self.waiting.lock() {
                w.remove(&conv_id);
            }
            self.update_busy();
            self.server.touch();
            let Some(decision) = decision else {
                if let Ok(mut m) = self.approvals.lock() {
                    m.remove(&step.id);
                }
                return Err(anyhow!("cancelled"));
            };
            match decision.as_str() {
                "deny" => {
                    step.status = "denied".into();
                    step.result = Some("The user declined this tool call.".into());
                    emit_step(msg, &step);
                    return Ok(());
                }
                "always" => {
                    if let Err(e) = self.mcp.set_tool_policy(&resolved.server, &resolved.tool, "auto") {
                        eprintln!("lumen: saving tool policy failed: {e:#}");
                    }
                }
                _ => {}
            }
        }

        step.status = "running".into();
        emit_step(msg, &step);
        let started = Instant::now();
        let out = self.mcp.call_tool(&pc.name, args, token.child_token()).await;
        step.ms = started.elapsed().as_millis() as u64;
        match out {
            Ok(o) => {
                step.status = if o.is_error { "error".into() } else { "done".into() };
                step.is_error = o.is_error;
                step.result = Some(o.text);
                step.images = o.images;
                step.ms = o.ms;
            }
            Err(e) => {
                if token.is_cancelled() {
                    return Err(anyhow!("cancelled"));
                }
                step.status = "error".into();
                step.is_error = true;
                step.result = Some(format!("{e:#}"));
            }
        }
        emit_step(msg, &step);
        self.server.touch();
        Ok(())
    }

    /// One streamed /v1/chat/completions call. Appends thinking and text steps to `msg` as they arrive.
    async fn stream_call(
        &self,
        conv_id: &str,
        msg: &mut AssistantMsg,
        body: &Value,
        route: &crate::providers::ProviderRoute,
        token: &CancellationToken,
    ) -> anyhow::Result<CallResult> {
        let url = endpoint_url(&route.base_url, "/chat/completions");
        let mut req = self.http.post(&url).json(body);
        if !route.api_key.trim().is_empty() {
            req = req.bearer_auth(route.api_key.trim());
        }
        let send = req.send();
        let resp = tokio::select! {
            r = send => r.context("Could not reach the model server")?,
            _ = token.cancelled() => return Err(anyhow!("cancelled")),
        };
        if !resp.status().is_success() {
            let code = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!(server_error_message(code.as_u16(), &text)));
        }

        let mut result = CallResult::default();
        let mut calls: Vec<PendingCall> = Vec::new();
        let mut stream = resp.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        let mut flusher: Option<Flusher> = None;
        let mut thinking_started: Option<Instant> = None;
        let mut phase = "";

        loop {
            let chunk = tokio::select! {
                c = stream.next() => c,
                _ = token.cancelled() => {
                    self.flush(conv_id, msg, &mut flusher, true);
                    close_thinking(msg, &mut thinking_started);
                    return Err(anyhow!("cancelled"));
                }
            };
            let Some(chunk) = chunk else { break };
            let chunk = chunk.context("The model server closed the stream")?;
            buf.extend_from_slice(&chunk);
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&line);
                let line = line.trim();
                let Some(data) = line.strip_prefix("data:") else { continue };
                let data = data.trim();
                if data == "[DONE]" {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
                if let Some(err) = v.get("error") {
                    let m = err.get("message").and_then(Value::as_str).unwrap_or("unknown error");
                    return Err(anyhow!("Model server error: {m}"));
                }
                if v.get("timings").is_some() {
                    result.timings = v.get("timings").cloned();
                }
                if v.get("usage").is_some_and(|u| !u.is_null()) {
                    result.usage = v.get("usage").cloned();
                }
                let Some(choice) = v.get("choices").and_then(|c| c.get(0)) else { continue };
                if let Some(fr) = choice.get("finish_reason").and_then(Value::as_str) {
                    result.finish_reason = Some(fr.to_string());
                }
                let Some(delta) = choice.get("delta") else { continue };

                if let Some(t) = delta.get("reasoning_content").and_then(Value::as_str)
                    && !t.is_empty() {
                        if phase != "thinking" {
                            phase = "thinking";
                            self.phase(conv_id, &msg.id, phase);
                        }
                        if thinking_started.is_none() {
                            thinking_started = Some(Instant::now());
                        }
                        self.push_delta(conv_id, msg, &mut flusher, "thinking", t);
                    }
                if let Some(t) = delta.get("content").and_then(Value::as_str)
                    && !t.is_empty() {
                        close_thinking(msg, &mut thinking_started);
                        if phase != "writing" {
                            phase = "writing";
                            self.phase(conv_id, &msg.id, phase);
                        }
                        self.push_delta(conv_id, msg, &mut flusher, "text", t);
                    }
                if let Some(tcs) = delta.get("tool_calls").and_then(Value::as_array) {
                    close_thinking(msg, &mut thinking_started);
                    if phase != "tool" {
                        phase = "tool";
                        self.phase(conv_id, &msg.id, phase);
                    }
                    for tc in tcs {
                        let i = tc.get("index").and_then(Value::as_u64).unwrap_or(calls.len().saturating_sub(1) as u64) as usize;
                        while calls.len() <= i {
                            calls.push(PendingCall::default());
                        }
                        if let Some(id) = tc.get("id").and_then(Value::as_str) {
                            calls[i].id = id.to_string();
                        }
                        if let Some(f) = tc.get("function") {
                            if let Some(n) = f.get("name").and_then(Value::as_str) {
                                calls[i].name.push_str(n);
                            }
                            if let Some(a) = f.get("arguments").and_then(Value::as_str) {
                                calls[i].args.push_str(a);
                            }
                        }
                    }
                }
            }
        }
        self.flush(conv_id, msg, &mut flusher, true);
        close_thinking(msg, &mut thinking_started);
        result.tool_calls = calls.into_iter().filter(|c| !c.name.is_empty()).collect();
        Ok(result)
    }

    fn push_delta(&self, conv_id: &str, msg: &mut AssistantMsg, flusher: &mut Option<Flusher>, kind: &'static str, text: &str) {
        // Append to the matching trailing step, or open a new one.
        let open_new = !matches!((msg.steps.last(), kind), (Some(Step::Thinking { .. }), "thinking") | (Some(Step::Text { .. }), "text"));
        if open_new {
            self.flush(conv_id, msg, flusher, true);
            msg.steps.push(if kind == "thinking" { Step::Thinking { text: String::new(), ms: 0 } } else { Step::Text { text: String::new() } });
        }
        match msg.steps.last_mut() {
            Some(Step::Thinking { text: t, .. }) | Some(Step::Text { text: t }) => t.push_str(text),
            _ => {}
        }
        let f = flusher.get_or_insert_with(|| Flusher { kind, buf: String::new(), last: Instant::now() });
        if f.kind != kind {
            self.flush(conv_id, msg, flusher, true);
            *flusher = Some(Flusher { kind, buf: String::new(), last: Instant::now() });
        }
        if let Some(f) = flusher.as_mut() {
            f.buf.push_str(text);
        }
        self.flush(conv_id, msg, flusher, false);
    }

    fn flush(&self, conv_id: &str, msg: &AssistantMsg, flusher: &mut Option<Flusher>, force: bool) {
        let Some(f) = flusher.as_mut() else { return };
        if f.buf.is_empty() || (!force && f.last.elapsed() < Duration::from_millis(33)) {
            return;
        }
        let text = std::mem::take(&mut f.buf);
        f.last = Instant::now();
        let ev = if f.kind == "thinking" {
            ChatEvent::ThinkingDelta { conv_id: conv_id.into(), msg_id: msg.id.clone(), text }
        } else {
            ChatEvent::TextDelta { conv_id: conv_id.into(), msg_id: msg.id.clone(), text }
        };
        (self.emit)(ev);
    }
}

fn close_thinking(msg: &mut AssistantMsg, started: &mut Option<Instant>) {
    if let Some(t0) = started.take()
        && let Some(Step::Thinking { ms, .. }) = msg.steps.iter_mut().rev().find(|s| matches!(s, Step::Thinking { .. })) {
            *ms += t0.elapsed().as_millis() as u64;
        }
}

#[derive(Default)]
struct Totals {
    prompt_n: f64,
    prompt_ms: f64,
    gen_n: f64,
    gen_ms: f64,
    cached: u64,
    draft_n: f64,
    draft_ok: f64,
    context: u64,
    started: Option<Instant>,
}

impl Totals {
    fn add(&mut self, call: &CallResult) {
        self.started.get_or_insert_with(Instant::now);
        if let Some(t) = &call.timings {
            let f = |k: &str| t.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            self.prompt_n += f("prompt_n");
            self.prompt_ms += f("prompt_ms");
            self.gen_n += f("predicted_n");
            self.gen_ms += f("predicted_ms");
            self.draft_n += f("draft_n");
            self.draft_ok += f("draft_n_accepted");
            self.cached = f("cache_n") as u64;
            self.context = (f("cache_n") + f("prompt_n") + f("predicted_n")) as u64;
        } else if let Some(u) = &call.usage {
            let f = |k: &str| u.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            self.prompt_n += f("prompt_tokens");
            self.gen_n += f("completion_tokens");
            self.context = (f("prompt_tokens") + f("completion_tokens")) as u64;
        }
    }

    fn stats(&self) -> Stats {
        Stats {
            prompt_tokens: self.prompt_n as u64,
            cached_tokens: self.cached,
            gen_tokens: self.gen_n as u64,
            gen_tps: if self.gen_ms > 0.0 { self.gen_n * 1000.0 / self.gen_ms } else { 0.0 },
            prompt_tps: if self.prompt_ms > 0.0 { self.prompt_n * 1000.0 / self.prompt_ms } else { 0.0 },
            ms: (self.prompt_ms + self.gen_ms) as u64,
            draft_acceptance: if self.draft_n > 0.0 { Some(self.draft_ok / self.draft_n) } else { None },
            context_tokens: self.context,
        }
    }
}

/// llama-server's chat template switches, per model family.
fn effort_kwargs(style: &str, effort: &str) -> Option<Value> {
    match (style, effort) {
        (_, "auto") | (_, "") => None,
        ("qwen4", e) => {
            let v = match e {
                "off" => "off",
                "low" => "low",
                "max" => "xhigh",
                _ => "high",
            };
            // llama-server adds enable_thinking=true by default; Qwen4's template rejects a mismatch with the effort.
            Some(json!({ "enable_thinking": v != "off", "reasoning_effort": v }))
        }
        (_, "off") => Some(json!({ "enable_thinking": false })),
        _ => Some(json!({ "enable_thinking": true })),
    }
}

fn server_error_message(code: u16, body: &str) -> String {
    let msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.pointer("/error/message").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| body.chars().take(400).collect());
    if msg.contains("exceed") && msg.contains("context") {
        format!("This chat no longer fits in the model's context ({msg}). Start a new chat, or remove large attachments.")
    } else {
        format!("Model server error {code}: {msg}")
    }
}

/// The system prompt stays the same for the whole day so llama-server can reuse its prompt cache.
fn system_prompt(settings: &Settings, project: Option<&Project>, has_tools: bool) -> String {
    let today = chrono::Local::now().format("%A, %-d %B %Y");
    let mut s = format!(
        "You are Lumen, a helpful assistant running locally on the user's own PC. Today is {today}.\n\
         Answer directly and precisely. Use Markdown. Put code in fenced blocks with a language tag.\n\
         When you write a complete web page, SVG image or other self-contained document the user may want to view, \
         put the whole thing in one fenced block (```html, ```svg or ```markdown) so the app can show it as a preview."
    );
    if has_tools {
        s.push_str(
            "\nYou can call tools from the user's connected apps (MCP servers). Use them when they help; \
             read their results carefully and say plainly if a tool failed.",
        );
    }
    if !settings.user_name.trim().is_empty() {
        s.push_str(&format!("\nThe user's name is {}.", settings.user_name.trim()));
    }
    if !settings.instructions.trim().is_empty() {
        s.push_str(&format!("\n\nThe user's preferences:\n{}", settings.instructions.trim()));
    }
    if let Some(p) = project {
        s.push_str(&format!("\n\nThis chat is part of the project \"{}\".", p.name));
        if !p.instructions.trim().is_empty() {
            s.push_str(&format!("\nProject instructions:\n{}", p.instructions.trim()));
        }
        for f in &p.files {
            if let Some(t) = &f.text {
                s.push_str(&format!("\n\n<project_file name=\"{}\">\n{}\n</project_file>", f.name, t));
            }
        }
    }
    s
}

/// Stored messages -> OpenAI chat messages. `current` is the assistant turn in progress
/// (its finished tool rounds are part of the request).
fn build_messages(system: &str, history: &[Message], current: &AssistantMsg, vision: bool) -> Vec<Value> {
    let mut out = vec![json!({ "role": "system", "content": system })];
    for m in history {
        match m {
            Message::User(u) => out.push(user_message(u, vision)),
            Message::Assistant(a) => push_assistant(&mut out, a),
        }
    }
    push_assistant(&mut out, current);
    out
}

fn user_message(u: &UserMsg, vision: bool) -> Value {
    let mut text = String::new();
    let mut images = Vec::new();
    for a in &u.attachments {
        match (a.kind.as_str(), &a.text, &a.data_url) {
            ("text", Some(t), _) => text.push_str(&format!("<attachment name=\"{}\">\n{}\n</attachment>\n\n", a.name, t)),
            ("image", _, Some(url)) if vision => images.push(json!({ "type": "image_url", "image_url": { "url": url } })),
            ("image", _, _) => text.push_str(&format!("[Image \"{}\" attached, but this model cannot see images.]\n\n", a.name)),
            _ => {}
        }
    }
    text.push_str(&u.text);
    if images.is_empty() {
        json!({ "role": "user", "content": text })
    } else {
        let mut parts = vec![json!({ "type": "text", "text": text })];
        parts.extend(images);
        json!({ "role": "user", "content": parts })
    }
}

/// Steps in order: text accumulates; a run of tool steps becomes one assistant message with
/// tool_calls, followed by one tool message per call. Thinking is not sent back.
fn push_assistant(out: &mut Vec<Value>, a: &AssistantMsg) {
    let mut text = String::new();
    let mut calls: Vec<&ToolStep> = Vec::new();
    let flush = |out: &mut Vec<Value>, text: &mut String, calls: &mut Vec<&ToolStep>| {
        if calls.is_empty() {
            if !text.trim().is_empty() {
                out.push(json!({ "role": "assistant", "content": std::mem::take(text) }));
            }
            return;
        }
        let tool_calls: Vec<Value> = calls
            .iter()
            .map(|c| json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": if serde_json::from_str::<Value>(&c.args).is_ok() { c.args.as_str() } else { "{}" } } }))
            .collect();
        out.push(json!({ "role": "assistant", "content": std::mem::take(text), "tool_calls": tool_calls }));
        for c in calls.drain(..) {
            let content = match c.status.as_str() {
                "denied" => "The user declined this tool call.".to_string(),
                _ => {
                    let r = c.result.clone().unwrap_or_else(|| "No result.".into());
                    if c.is_error { format!("Error: {r}") } else { r }
                }
            };
            out.push(json!({ "role": "tool", "tool_call_id": c.id, "content": content }));
        }
    };
    for s in &a.steps {
        match s {
            Step::Thinking { .. } => {}
            Step::Text { text: t } => {
                if !calls.is_empty() {
                    flush(out, &mut text, &mut calls);
                }
                text.push_str(t);
            }
            Step::Tool(t) => {
                // Unfinished tool steps (stopped turns) cannot be replayed.
                if matches!(t.status.as_str(), "done" | "error" | "denied") {
                    calls.push(t);
                }
            }
        }
    }
    flush(out, &mut text, &mut calls);
}

/// A title from the first user message: no model call (it would evict the server's prompt cache).
pub fn title_from(conv: &Conversation) -> String {
    let first = conv.messages.iter().find_map(|m| match m {
        Message::User(u) => Some(if u.text.trim().is_empty() {
            u.attachments.first().map(|a| a.name.clone()).unwrap_or_default()
        } else {
            u.text.clone()
        }),
        _ => None,
    });
    let line = first.unwrap_or_default();
    let line = line.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("New chat");
    let line = line.trim_start_matches(['#', '>', '-', '*', ' ']);
    if line.chars().count() <= 60 {
        return line.to_string();
    }
    let cut: String = line.chars().take(60).collect();
    match cut.rfind(' ') {
        Some(i) if i > 30 => format!("{}…", &cut[..i]),
        _ => format!("{cut}…"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_carry_the_role_and_type_tags_the_ui_reads() {
        let start = ChatEvent::TurnStart { conv_id: "c".into(), message: Message::Assistant(AssistantMsg::default()) };
        let v = serde_json::to_value(&start).unwrap();
        assert_eq!(v["type"], "turn-start");
        assert_eq!(v["convId"], "c");
        assert_eq!(v["message"]["role"], "assistant");
        let tool = ChatEvent::Tool { conv_id: "c".into(), msg_id: "m".into(), step: Step::Tool(ToolStep::default()) };
        let v = serde_json::to_value(&tool).unwrap();
        assert_eq!(v["step"]["type"], "tool");
        assert_eq!(v["msgId"], "m");
        let failed = ChatEvent::Failed { conv_id: "c".into(), error: "x".into() };
        assert_eq!(serde_json::to_value(&failed).unwrap()["type"], "failed");
    }

    fn tool(id: &str, status: &str, result: &str) -> Step {
        Step::Tool(ToolStep { id: id.into(), name: "s__t".into(), args: "{\"a\":1}".into(), status: status.into(), result: Some(result.into()), ..Default::default() })
    }

    #[test]
    fn assistant_steps_map_to_tool_rounds() {
        let a = AssistantMsg {
            steps: vec![
                Step::Thinking { text: "hmm".into(), ms: 5 },
                Step::Text { text: "Let me look.".into() },
                tool("c1", "done", "42"),
                tool("c2", "denied", "x"),
                Step::Text { text: "It is 42.".into() },
            ],
            ..Default::default()
        };
        let mut out = Vec::new();
        push_assistant(&mut out, &a);
        assert_eq!(out.len(), 4);
        assert_eq!(out[0]["content"], "Let me look.");
        assert_eq!(out[0]["tool_calls"].as_array().map(Vec::len), Some(2));
        assert_eq!(out[1]["role"], "tool");
        assert_eq!(out[1]["content"], "42");
        assert_eq!(out[2]["content"], "The user declined this tool call.");
        assert_eq!(out[3]["content"], "It is 42.");
    }

    #[test]
    fn unfinished_tools_are_not_replayed() {
        let a = AssistantMsg { steps: vec![Step::Text { text: "a".into() }, tool("c1", "running", "")], ..Default::default() };
        let mut out = Vec::new();
        push_assistant(&mut out, &a);
        assert_eq!(out.len(), 1);
        assert!(out[0].get("tool_calls").is_none());
    }

    #[test]
    fn effort_maps_per_model_family() {
        assert_eq!(effort_kwargs("qwen4", "auto"), None);
        assert_eq!(effort_kwargs("qwen4", "max"), Some(json!({ "enable_thinking": true, "reasoning_effort": "xhigh" })));
        assert_eq!(effort_kwargs("qwen4", "off"), Some(json!({ "enable_thinking": false, "reasoning_effort": "off" })));
        assert_eq!(effort_kwargs("thinking", "off"), Some(json!({ "enable_thinking": false })));
        assert_eq!(effort_kwargs("thinking", "high"), Some(json!({ "enable_thinking": true })));
    }

    #[test]
    fn titles_come_from_the_first_line() {
        let mut c = Conversation::default();
        c.messages.push(Message::User(UserMsg { text: "\n# Fix the havana texture on SDNA-263354 temples please, the left side is darker than the right".into(), ..Default::default() }));
        let t = title_from(&c);
        assert!(t.starts_with("Fix the havana texture"));
        assert!(t.chars().count() <= 61);
        assert!(t.ends_with('…'));
    }

    #[test]
    fn text_attachments_are_inlined_and_images_noted_without_vision() {
        let u = UserMsg {
            text: "Summarise".into(),
            attachments: vec![
                Attachment { name: "a.txt".into(), kind: "text".into(), text: Some("hello".into()), ..Default::default() },
                Attachment { name: "b.png".into(), kind: "image".into(), data_url: Some("data:image/png;base64,AA".into()), ..Default::default() },
            ],
            ..Default::default()
        };
        let v = user_message(&u, false);
        let c = v["content"].as_str().unwrap_or_default();
        assert!(c.contains("<attachment name=\"a.txt\">\nhello"));
        assert!(c.contains("cannot see images"));
        let v = user_message(&u, true);
        assert_eq!(v["content"].as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn context_overflow_gets_a_plain_message() {
        let m = server_error_message(400, r#"{"error":{"message":"the request exceeds the available context size"}}"#);
        assert!(m.starts_with("This chat no longer fits"));
    }
}
