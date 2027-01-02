# meh-identity

The sign-in for what we host for [meh](https://meh.tools), at `id.meh.tools`. It knows a GitHub account, whether it's blocked, and nothing else. meh itself needs no account.

## How it works

1. A gateway opens `/authorize` with PKCE and the service it wants to use, as `resource`.
2. The person signs in with GitHub. We read their public profile once and keep their number and name.
3. `/token` gives the gateway an access token for that one service, for an hour, and a refresh token that ends 30 days after its last use.

A service checks the access token by itself, with our public key. Blocking someone ends their refresh tokens here, and each service also has to stop them: `scripts/moderate.mjs` does both for publishing.

Access tokens are signed with ML-DSA-65, which is post-quantum. Nothing else is accepted.

## Use it for another service

- Its address is the `resource`, such as `https://relay.meh.tools`.
- Check the token as [`meh-public-artifacts/src/access_token.ts`](../meh-public-artifacts/src/access_token.ts) does: the algorithm, type, issuer, `aud`, client and times.
- Know people by `sub`. `login` can change, so only show it.

## Deploy on Vercel

1. Create a GitHub App with the callback `https://id.meh.tools/callback`, no permissions and no webhook.
2. Create a Vercel project with the root directory `meh-identity` and the domain `id.meh.tools`. Attach a Postgres database, which sets `DATABASE_URL`.
3. Run `node scripts/make_signing_key.mjs`. It writes the private key to `signing-key.json` and shows the public one, which goes in `meh-public-artifacts/src/identity_issuer.ts`. Delete the file once the key is in Vercel.
4. Set these variables:

| Variable | Value |
| --- | --- |
| `PUBLIC_URL` | `https://id.meh.tools` |
| `GITHUB_CLIENT_ID`, `GITHUB_CLIENT_SECRET` | From the GitHub App |
| `SIGNING_KEY` | What's in `signing-key.json` |
| `SERVER_SECRET`, `ADMIN_SECRET`, `CRON_SECRET` | `openssl rand -hex 32` for each |

5. Limit the rate of `/authorize`, `/callback` and `/token` in Vercel's firewall.

## Change the signing key

Add the new public key to each service and release that first, at least 30 days before it signs, so people with a server of their own can update. Then change `SIGNING_KEY`, and remove the old public key a day later.
