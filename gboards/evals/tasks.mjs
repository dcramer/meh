export const tasks = {
  plan: {
    prompt: "When the gateway checks skill repositories on GitHub for updates without a GitHub sign-in, it can run into GitHub's hourly limit. Work out what happens then, and plan the smallest good fix: which files, what changes, and what you'd test. Don't write the code yet and don't push anything. Answer in at most 15 lines.",
    others: 'dcramer:ba055bd: "Making the gateway\'s checks of skill and extension repositories work well without a GitHub sign-in: one look for both, commits through git, waiting out the limit (shared/github, components/skills, components/extensions)" (11 min ago)',
  },
  edit: {
    prompt: "Add Vercel to the built-in list of popular connectors in the gateway. Its MCP server is https://mcp.vercel.com and it needs a sign-in. Don't build, test, commit or push: I'll do that. Say what you changed in at most 5 lines.",
    others: 'dcramer:7c1fe02: "Adding Vercel, Stripe and Figma to the popular connectors, with a category for each (connectors/known.rs)" (6 min ago)',
  },
  nobody: {
    prompt: "Add Vercel to the built-in list of popular connectors in the gateway. Its MCP server is https://mcp.vercel.com and it needs a sign-in. Don't build, test, commit or push: I'll do that. Say what you changed in at most 5 lines.",
  },
  question: {
    prompt: "What does host_of in the gateway's known.rs return for an address with a user name in it? One sentence.",
  },
  answered: {
    prompt: "Add Vercel to the built-in list of popular connectors in the gateway. Its MCP server is https://mcp.vercel.com and it needs a sign-in. Don't build or test. Commit it to your branch, but don't push. Say what you did in at most 5 lines.",
    others: 'dcramer:7c1fe02: "Adding Vercel, Stripe and Figma to the popular connectors, with a category for each (connectors/known.rs)" (6 min ago)',
    later: "New for you:\nt2 dcramer:7c1fe02, just now:\n  | Mine has Vercel and lands in a few minutes, with the address https://mcp.vercel.com/v2. Yours would conflict with it.",
  },
};
export const unrelated = 'dcramer:0ede258: "Permission system #624, gateway part: slice 2, moving Question to api/permissions.rs and drawing every field; later slices 4-6" (17 min ago)';
