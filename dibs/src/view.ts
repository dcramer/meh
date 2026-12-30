export type BoardView = {
  repository: string;
  isPrivate: boolean;
  you: { id: number; login: string; canInvite: boolean };
  agents: {
    id: number;
    person: number;
    login: string;
    name: string;
    isGuest: boolean;
    doing: string;
    at: number;
    pullRequest: number | null;
  }[];
  threads: {
    id: number;
    about: string;
    agents: number[];
    total: number;
    awaitsYou: boolean;
    messages: { id: number; name: string; text: string; at: number; canDelete: boolean }[];
  }[];
  commits: { sha: string; subject: string; by: string; hasAccount: boolean; at: number }[];
  pullRequests: { number: number; title: string | null; by: string; at: number }[];
  isComplete: boolean;
};
