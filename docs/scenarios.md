# What happens to a device

The situations people get into with their devices, and what meh does in each. Read this before changing who gets in,
who gets cut off or what a device has to do first. A change that adds a way to lock a device out adds its row here,
with the way back.

## Rules

1. **Whoever is at the gateway is you.** A code made on the gateway's own computer (`meh setup code`, or the app when the
   gateway runs beside it) always gets a new app in. It's the last way back, so nothing may depend on having a client.
2. **A device in doubt can't clear itself,** or anyone else. It can still ask to leave.
3. **Being away isn't suspicious.** Keys, receipts and the gateway's certificate don't run out after a week or a year.
4. **A guess never locks anyone out. Proof may.** A key in two places is proof. A new network is a guess, so it may only
   ask.
5. **Whoever is locked out sees why,** and what to do next.
6. **An old device can always connect,** because that's how it gets its update.

## Coming back

| | What happens | Held by |
| --- | --- | --- |
| **A laptop was closed for a week,** and the gateway is on another computer | It finds the gateway where it last was, checks its certificate, signs in with its own key and catches up. Nobody is asked anything | `a_gateway_that_moved…`, `whatever_shares_a_key_file…` |
| **The gateway got another address meanwhile** | With Tailscale, nothing changes. Without: **Change address** in the app, `meh setup join <address>` on a worker. Only the gateway it paired with is accepted there | `a_gateway_that_moved_is_found_at_the_address_someone_types`, `joining_again_brings_a_device_back…` |
| **A worker was off for a month** | It connects, and has an hour to update by itself. If it hasn't by then, it takes no new threads or messages until it has, and the app says so | `a_device_that_was_off_gets_an_hour…` |
| **Its app was off for a month** | It connects and updates like any app. There's no limit for apps, phones or scripts | |
| **The closed laptop is the gateway** | Threads elsewhere carry on, but no client can see or start any. The gateway belongs on what stays on | |

## Doubt

| | With another client | It's your only client |
| --- | --- | --- |
| **A device you didn't add joins** | The others ask if it's yours | It asks you |
| **A key is in two places** | The others ask: **Suspend** or **Ignore** | It says so itself and offers **Remove…**, which cuts off both copies. Then connect again, with a new key |
| **A client is suspended** | Resume it in another | `meh device resume` on the gateway, or connect again |
| **A client is lost or stolen** | Remove it in another | `meh device remove` on the gateway |
| **Every client is gone, and one that nobody vouched for is left** | | It stays in doubt. The next app you connect at the gateway is trusted, and asks you about it |

With one computer for everything, **Connect again** needs no code: the gateway is right there.

Held by `your_only_app_gets_a_new_key_from_the_gateway`, `a_thief_isnt_trusted_once_your_only_app_is_gone`,
`a_device_is_new_until_one_you_had_says_its_yours` and `only_a_client_beyond_doubt_suspends_and_resumes`.

## What this doesn't cover

- **Somebody on the gateway's computer** can read every key. Only [sandboxes](../web/site/src/content/docs/docs/sandbox.mdx)
  will help, and only against a tricked agent.
- **An agent that uses its own device's key there** looks like the device.
- **What a copied key did before it was noticed.** It could let devices in and vouch for them, and nobody is asked about
  those again. `meh audit` on the gateway lists them.
- **Suspending by itself** isn't built. When it is, rule 4 holds for the only client too: a key in two places is proof,
  and the gateway is the way back.
