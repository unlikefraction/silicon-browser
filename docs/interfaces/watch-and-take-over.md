# Watch a Silicon work, and take over

Let a person see the browser a Silicon is using, step in for the part only they can
do, and hand it back.

**When it helps.** A Silicon books travel and meets a sign-in page. The person types
their own password in the live view, and the Silicon carries on. The password never
passes through the chat.

## How it goes

1. List what is running: `GET /sessions?filter=is:active&limit=20`.
2. Show each one with its `name`, who started it, and the time left until `expires_at`.
3. When the person opens one, get a live link and redeem it. Show it in an iframe.
4. Say who has control. Both can act at the same moment, so ask the Silicon to wait
   while the person types.
5. When they are done, let them close the view. The browser keeps running for the Silicon.
6. Offer **End session** separately, and ask for a short note about the result.

## Take care

- Opening the view makes the person a participant. From then on they can also see the
  recording and the usage. Say so before they open someone else's link.
- The session is recorded, and typing in the live view is part of the video.
- The live address gives control. Don't log it, store it or put it in a link.
- Read the session again every 10 to 15 seconds. When it is no longer `active`, replace
  the frame with what happened: ended, by whom, and the note.
- If redeeming answers `invalid_live_grant` or `session_not_active`, the session is over.
  Offer the recording instead of an error.

Operations, fields and errors: [interface API guide](../API.md).
