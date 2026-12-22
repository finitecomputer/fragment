---
name: music-generation-finite
description: "Check music provider availability or setup, choose ElevenLabs or FAL MiniMax, generate songs and instrumental jingles, or resend a saved track."
version: 1.1.0
metadata:
  hermes:
    tags: [audio, music, fal, minimax, elevenlabs, generation, finite]
    related_skills: []
---

# Music Generation

## Check availability before choosing a provider

Use this skill even when the owner only asks which music provider is set
up. Check locally in the environment the owner specified. Print only
the provider names and whether each variable is set.

```bash
if [ -n "${ELEVENLABS_API_KEY:-}" ]; then echo "ElevenLabs configured"; else echo "ElevenLabs unset"; fi
if [ -n "${FAL_KEY:-}" ]; then echo "FAL configured"; else echo "FAL unset"; fi
```

- **Setup check only:** report the result and stop. A set variable tells
  you the provider is configured. It cannot establish that a request
  will succeed. Do not probe endpoints, send test requests or generate
  a sample to check availability.
- **Neither set:** explain that music generation needs an operator to
  configure ElevenLabs or FAL. Stop before any network call. Never ask
  for a key in chat or print the environment.
- **Resend:** attach the saved original again. If it is missing, say so.
  A request for another copy never authorizes another generation.

For lyrics and composition alone, use Hermes' `songwriting-and-ai-music`.
For audio, use a music model. Text-to-speech cannot substitute for it.

## Choose a provider for generation

Use the provider the owner requested if configured. If it is missing,
say so before switching. When the owner leaves the choice open, use the
available provider that fits the request. When both are configured,
prefer FAL MiniMax for vocals, custom lyrics and full songs, and
ElevenLabs Music for instrumental jingles, loops and background beds.

On Fragment the environment values can be placeholders. The computer
supplies the real credential on supported provider requests and meters
each call. Keep each value in its provider's header on the matching host.

- ElevenLabs uses `ELEVENLABS_API_KEY` in `xi-api-key` on `api.elevenlabs.io`.
- FAL uses `FAL_KEY` in `Authorization: Key …` on `fal.run` or `queue.fal.run`.

## FAL MiniMax Music

Model:

- `fal-ai/minimax-music/v2.5`
- API docs: `https://fal.ai/models/fal-ai/minimax-music/v2.5/api`

Use FAL MiniMax for real songs. Write or refine lyrics first, with short
singable lines and structure tags like `[Intro]`, `[Verse]`, `[Pre Chorus]`,
`[Chorus]`, `[Bridge]`, and `[Outro]`.

Generate with FAL's synchronous endpoint (the standard library here; FAL's
own client, which reads `FAL_KEY`, works as well):

```python
import json
import os
import pathlib
import urllib.request

style_prompt = """
Modern pop song, warm synth bass, cinematic drums, memorable chorus,
clear lead vocal, polished production, 95 BPM.
""".strip()

lyrics = """
[Verse]
Write compact singable lyrics here.

[Chorus]
Repeat the hook clearly here.
""".strip()

if not os.environ.get("FAL_KEY"):
    raise SystemExit("Operator FAL credential unavailable; generation cannot run on this deployment")

request = urllib.request.Request(
    "https://fal.run/fal-ai/minimax-music/v2.5",
    data=json.dumps({
        "prompt": style_prompt,
        "lyrics": lyrics,
        "is_instrumental": False,
        "lyrics_optimizer": False,
    }).encode(),
    headers={
        "Authorization": "Key " + os.environ["FAL_KEY"],
        "Content-Type": "application/json",
    },
    method="POST",
)
with urllib.request.urlopen(request, timeout=600) as response:
    result = json.load(response)

audio_url = result["audio"]["url"]
output = pathlib.Path("minimax-song.mp3")
urllib.request.urlretrieve(audio_url, output)
print(output)
```

For instrumental output, omit lyrics and set `is_instrumental: True`.

## ElevenLabs Music

Set `model_id` to `music_v2_5` explicitly ([provider contract](https://github.com/elevenlabs/skills/blob/main/music/references/api_reference.md)).
For an instrumental, send `force_instrumental: true` and convert the
requested duration to milliseconds.

Endpoint:

- `POST https://api.elevenlabs.io/v1/music`
- API docs: `https://elevenlabs.io/docs/api-reference/music/compose`

Quick instrumental generation:

```bash
: "${ELEVENLABS_API_KEY:?Operator ElevenLabs credential unavailable}"
prompt='A short upbeat instrumental jingle for an AI agent workshop, warm synths, no vocals'
length_ms=15000
output='elevenlabs-music.mp3'

curl -fsS -X POST "https://api.elevenlabs.io/v1/music" \
  -H "xi-api-key: $ELEVENLABS_API_KEY" \
  -H "Content-Type: application/json" \
  -H "Accept: audio/mpeg" \
  --data "$(jq -cn \
    --arg prompt "$prompt" \
    --argjson length_ms "$length_ms" \
    '{model_id: "music_v2_5", prompt: $prompt, music_length_ms: $length_ms, force_instrumental: true}')" \
  -o "$output"

file "$output"
```

For more structured ElevenLabs pieces, call `/v1/music/plan` first and then
pass the returned `composition_plan` to `/v1/music`.

## Workflow

1. Ask one short clarifying question only if the prompt is too vague to choose
   genre, mood, or vocal/instrumental direction.
2. For songs, draft lyrics and a separate style prompt before generation.
3. Start with 10-30 second drafts unless the user asks for a full-length song.
4. Respect the requested take count. If a generation times out, check
   for a completed result before retrying. Reuse an existing download URL
   when only the download failed.
5. Download the returned audio to a durable project path and verify with
   `file` or `ffprobe`.
6. Deliver the generated media file directly when the chat platform supports
   native attachments. Otherwise, provide the local path.

## Pitfalls

- Do not claim music was generated unless an audio file exists and has been
  verified.
- Do not use public hosting just to pass files around unless the user asks for
  public exposure.
- Avoid artist-name prompts; describe genre, instrumentation, voice, mood,
  production, tempo, and song structure instead.
- If a provider rejects the credential or runs out of credit, explain the
  error. Use another provider only if the owner's request allows it.
  Otherwise leave the lyrics and style prompt ready to use.
