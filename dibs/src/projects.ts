import type { Env } from "./env.ts";

const MOST_PEEKED = 12;
const MOST_LISTED = 60;

export type Project = { name: string; people?: string[]; agents?: number; waiting?: number; waitingAt?: number | null };

export async function listProjects(env: Env, person: number): Promise<{ projects: Project[]; hidden: number }> {
  const account = env.accountOf(person);
  const repositories = await account.repositories();
  const projects = await Promise.all(
    repositories.slice(0, MOST_LISTED).map(async (repository, at): Promise<Project | undefined> => {
      if (at >= MOST_PEEKED) return { name: repository.name };
      const seen = await env.boardOf(repository.id).peek(person);
      if (!("refused" in seen)) return { name: repository.name, ...seen };
      if (seen.refused === "github_unavailable") return { name: repository.name };
      if (seen.refused === "not_accepted") return undefined;
      await account.forgetRepository(repository.id);
      return undefined;
    }),
  );
  return { projects: projects.filter((project) => project !== undefined), hidden: Math.max(0, repositories.length - MOST_LISTED) };
}
