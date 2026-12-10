<script lang="ts" module>
  import type { Component } from 'svelte';
  // Animated (CSS-only) Lucide ports: they animate on their own hover or when `animate` is set.
  import ActivityA from '@jis3r/icons/icons/activity';
  import ArrowDownA from '@jis3r/icons/icons/arrow-down';
  import ArrowUpA from '@jis3r/icons/icons/arrow-up';
  import BellA from '@jis3r/icons/icons/bell';
  import BotA from '@jis3r/icons/icons/bot';
  import CheckA from '@jis3r/icons/icons/check';
  import CheckCheckA from '@jis3r/icons/icons/check-check';
  import ChevronDownA from '@jis3r/icons/icons/chevron-down';
  import ChevronRightA from '@jis3r/icons/icons/chevron-right';
  import ChevronUpA from '@jis3r/icons/icons/chevron-up';
  import CircleAlertA from '@jis3r/icons/icons/circle-alert';
  import CircleCheckA from '@jis3r/icons/icons/circle-check';
  import ClipboardA from '@jis3r/icons/icons/clipboard';
  import CopyA from '@jis3r/icons/icons/copy';
  import CopyCheckA from '@jis3r/icons/icons/copy-check';
  import CpuA from '@jis3r/icons/icons/cpu';
  import DownloadA from '@jis3r/icons/icons/download';
  import EyeA from '@jis3r/icons/icons/eye';
  import FileTextA from '@jis3r/icons/icons/file-text';
  import GaugeA from '@jis3r/icons/icons/gauge';
  import HammerA from '@jis3r/icons/icons/hammer';
  import HistoryA from '@jis3r/icons/icons/history';
  import HouseA from '@jis3r/icons/icons/house';
  import KeyboardA from '@jis3r/icons/icons/keyboard';
  import LayersA from '@jis3r/icons/icons/layers';
  import LightbulbA from '@jis3r/icons/icons/lightbulb';
  import Maximize2A from '@jis3r/icons/icons/maximize-2';
  import MessageCircleA from '@jis3r/icons/icons/message-circle';
  import MessageSquarePlusA from '@jis3r/icons/icons/message-square-plus';
  import MinusA from '@jis3r/icons/icons/minus';
  import PanelLeftA from '@jis3r/icons/icons/panel-left';
  import PanelLeftCloseA from '@jis3r/icons/icons/panel-left-close';
  import PanelLeftOpenA from '@jis3r/icons/icons/panel-left-open';
  import PaperclipA from '@jis3r/icons/icons/paperclip';
  import PencilA from '@jis3r/icons/icons/pencil';
  import PlayA from '@jis3r/icons/icons/play';
  import PlusA from '@jis3r/icons/icons/plus';
  import PowerOffA from '@jis3r/icons/icons/power-off';
  import RefreshCwA from '@jis3r/icons/icons/refresh-cw';
  import RocketA from '@jis3r/icons/icons/rocket';
  import RotateCcwA from '@jis3r/icons/icons/rotate-ccw';
  import SearchA from '@jis3r/icons/icons/search';
  import SendA from '@jis3r/icons/icons/send';
  import SettingsA from '@jis3r/icons/icons/settings';
  import ShieldCheckA from '@jis3r/icons/icons/shield-check';
  import SlidersHorizontalA from '@jis3r/icons/icons/sliders-horizontal';
  import SparklesA from '@jis3r/icons/icons/sparkles';
  import SquarePenA from '@jis3r/icons/icons/square-pen';
  import StarA from '@jis3r/icons/icons/star';
  import SunA from '@jis3r/icons/icons/sun';
  import TerminalA from '@jis3r/icons/icons/terminal';
  import TimerA from '@jis3r/icons/icons/timer';
  import Trash2A from '@jis3r/icons/icons/trash-2';
  import UnplugA from '@jis3r/icons/icons/unplug';
  import XA from '@jis3r/icons/icons/x';
  // Static Lucide icons for names the animated set lacks; Icon adds a small motion of its own.
  import BookOpen from '@lucide/svelte/icons/book-open';
  import Brain from '@lucide/svelte/icons/brain';
  import Code from '@lucide/svelte/icons/code';
  import Ellipsis from '@lucide/svelte/icons/ellipsis';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import FileCode from '@lucide/svelte/icons/file-code';
  import Folder from '@lucide/svelte/icons/folder';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import FolderPlus from '@lucide/svelte/icons/folder-plus';
  import Globe from '@lucide/svelte/icons/globe';
  import Image from '@lucide/svelte/icons/image';
  import Info from '@lucide/svelte/icons/info';
  import LoaderCircle from '@lucide/svelte/icons/loader-circle';
  import Moon from '@lucide/svelte/icons/moon';
  import Monitor from '@lucide/svelte/icons/monitor';
  import Pin from '@lucide/svelte/icons/pin';
  import PinOff from '@lucide/svelte/icons/pin-off';
  import Plug from '@lucide/svelte/icons/plug';
  import Power from '@lucide/svelte/icons/power';
  import Save from '@lucide/svelte/icons/save';
  import Server from '@lucide/svelte/icons/server';
  import Square from '@lucide/svelte/icons/square';
  import Upload from '@lucide/svelte/icons/upload';
  import WandSparkles from '@lucide/svelte/icons/wand-sparkles';
  import Wrench from '@lucide/svelte/icons/wrench';
  import Zap from '@lucide/svelte/icons/zap';

  const ANIMATED: Record<string, Component<any>> = {
    activity: ActivityA, 'arrow-down': ArrowDownA, 'arrow-up': ArrowUpA, bell: BellA, bot: BotA, check: CheckA,
    'check-check': CheckCheckA, 'chevron-down': ChevronDownA, 'chevron-right': ChevronRightA, 'chevron-up': ChevronUpA,
    'circle-alert': CircleAlertA, 'circle-check': CircleCheckA, clipboard: ClipboardA, copy: CopyA, 'copy-check': CopyCheckA,
    cpu: CpuA, download: DownloadA, eye: EyeA, 'file-text': FileTextA, gauge: GaugeA, hammer: HammerA, history: HistoryA,
    house: HouseA, keyboard: KeyboardA, layers: LayersA, lightbulb: LightbulbA, 'maximize-2': Maximize2A,
    'message-circle': MessageCircleA, 'message-square-plus': MessageSquarePlusA, minus: MinusA, 'panel-left': PanelLeftA,
    'panel-left-close': PanelLeftCloseA, 'panel-left-open': PanelLeftOpenA, paperclip: PaperclipA, pencil: PencilA,
    play: PlayA, plus: PlusA, 'power-off': PowerOffA, 'refresh-cw': RefreshCwA, rocket: RocketA, 'rotate-ccw': RotateCcwA,
    search: SearchA, send: SendA, settings: SettingsA, 'shield-check': ShieldCheckA, 'sliders-horizontal': SlidersHorizontalA,
    sparkles: SparklesA, 'square-pen': SquarePenA, star: StarA, sun: SunA, terminal: TerminalA, timer: TimerA,
    'trash-2': Trash2A, unplug: UnplugA, x: XA,
  };

  const STATIC: Record<string, Component<any>> = {
    'book-open': BookOpen, brain: Brain, code: Code, ellipsis: Ellipsis, 'external-link': ExternalLink,
    'file-code': FileCode, folder: Folder, 'folder-open': FolderOpen, 'folder-plus': FolderPlus, globe: Globe,
    image: Image, info: Info, 'loader-circle': LoaderCircle, moon: Moon, monitor: Monitor, pin: Pin, 'pin-off': PinOff,
    plug: Plug, power: Power, save: Save, server: Server, square: Square, upload: Upload, 'wand-sparkles': WandSparkles,
    wrench: Wrench, zap: Zap,
  };

  export type IconName = string;
</script>

<script lang="ts">
  interface Props {
    name: IconName;
    size?: number;
    /** Play the icon's animation (e.g. while its button is hovered). */
    animate?: boolean;
    stroke?: number;
    class?: string;
  }
  let { name, size = 18, animate = false, stroke = 2, class: cls = '' }: Props = $props();

  const A = $derived(ANIMATED[name]);
  const S = $derived(STATIC[name]);
</script>

{#if A}
  <span class="icon {cls}" style:--s="{size}px"><A {size} {animate} strokeWidth={stroke} /></span>
{:else if S}
  <span class="icon static i-{name} {cls}" class:animate style:--s="{size}px"><S {size} strokeWidth={stroke} /></span>
{/if}

<style>
  .icon {
    display: inline-grid;
    place-items: center;
    width: var(--s);
    height: var(--s);
    flex: none;
    line-height: 0;
  }
  .icon :global(> div) {
    display: grid !important;
    place-items: center;
  }
  .icon :global(svg) {
    display: block;
  }
  .static :global(svg) {
    transition: transform 0.45s var(--ease-spring);
    transform-origin: 50% 50%;
  }
  .static.animate :global(svg) {
    transform: translateY(-1px) scale(1.1);
  }
  .i-pin.animate :global(svg),
  .i-pin-off.animate :global(svg) {
    transform: rotate(-24deg) scale(1.08);
  }
  .i-moon.animate :global(svg) {
    transform: rotate(-28deg) scale(1.06);
  }
  .i-wrench.animate :global(svg) {
    transform: rotate(-35deg);
  }
  .i-plug.animate :global(svg) {
    transform: translate(1px, -1px) rotate(12deg);
  }
  .i-external-link.animate :global(svg) {
    transform: translate(1px, -1px);
  }
  .i-folder.animate :global(svg),
  .i-folder-plus.animate :global(svg) {
    transform: translateY(-1.5px) rotate(-4deg);
  }
  .i-globe.animate :global(svg) {
    transform: rotate(40deg);
  }
  .i-loader-circle :global(svg) {
    animation: spin 0.9s linear infinite;
  }
  .i-brain.animate :global(svg),
  .i-zap.animate :global(svg) {
    animation: pulse 0.9s ease-in-out infinite;
  }
  .i-power.animate :global(svg) {
    transform: scale(1.12);
    color: var(--ember);
  }
  .i-square :global(svg) {
    fill: currentColor;
  }
</style>
