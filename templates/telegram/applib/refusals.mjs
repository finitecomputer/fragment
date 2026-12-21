// What a connector does when its platform refuses it for good (FIN-1294,
// B2), the same for each that meets such refusals (Telegram's and
// Slack's; SimpleX's door answers its own as words): a refusal it would
// give again however often it is asked (its token revoked, its person
// unreachable) ends the run, which returns saying so and keeps it as its
// door's trouble, in its owner's words (its `refused` operation, which
// `state().refused` answers and Settings shows), until its platform
// delivers again, or its owner connects or pairs again. Thrown instead,
// its run would be held, and five held in ten minutes pause its trigger
// (cell/src/jobs.rs, AUTO_PAUSE_HELD): nothing more of its agent's would
// go, and no one would know. Any other failure still fails its step, to
// be tried again.

/// A refusal no retry mends, said in its owner's words.
export class Refused extends Error {}

/// `run`'s answer, or, should its platform refuse it for good, its door's
/// trouble kept and said.
export async function refusing(job, run) {
  try {
    return await run();
  } catch (e) {
    if (!(e instanceof Refused)) throw e;
    await job.call("refused", { error: e.message });
    return { sent: 0, why: "refused", refused: e.message };
  }
}
