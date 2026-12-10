import { api } from './api';
import { app } from './state.svelte';
import type { Project } from './types';

/** Creates an empty project, refreshes the list and opens it. Throws on failure: callers use app.fail. */
export async function createProject(name = 'New project'): Promise<Project> {
  const project = await api.saveProject({
    id: '', name, description: '', instructions: '', files: [], createdAt: 0, updatedAt: 0,
  });
  await app.refreshProjects();
  app.openProject(project.id);
  return project;
}
