# Stay signed in with a shared profile

Sign in to a website once, and let the right people and Silicons use that sign-in
later, without passing the password around.

**When it helps.** A finance team's supplier portal wants a code by text message at
each new sign-in. One person signs in with the profile "Supplier portal". From then
on, the team's Silicon downloads the invoices every month.

## How it goes

1. Create a profile. Let the person choose its `location` from `GET /proxy-locations`,
   and say that it can't be changed later.
2. Start a session with it, show the live view, and let the person sign in.
3. End the session. That saves the sign-in.
4. Share the profile: `PATCH /profiles/{id}` with the full `access` list.
5. From now on, `POST /sessions` with that `profile_id` starts signed in.

## Take care

- Whoever is on the list can use every account signed in there. Before you share,
  show which sign-ins you know of and ask the owner to confirm.
- `access` replaces the whole list. Read the profile first, keep the selectors you
  got, and add to them.
- A grant with `"pending": true` gives no access yet: nobody with that ID has used
  Browser. Show it as waiting.
- One session at a time. On `profile_busy`, show who is using it and until when, from
  `details`, and offer to try later. Don't end their session.
- When websites sign the profile out, the owner has to sign in again. A Silicon should
  ask for that instead of trying a password.

Operations, fields and errors: [interface API guide](../API.md).
