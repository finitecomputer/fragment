---
name: image-generation-finite
description: Make and edit images in your owner's studio, a fragment you both see, with Cloudflare's FLUX models, billed to your owner. Use when the human asks you to draw, generate, illustrate, change or combine images. Replaces fal-image-editing on fragment.
triggers:
  - generate an image
  - draw a picture
  - make an illustration
  - edit this photo
---

# Image generation

Images are made in a **studio**, a fragment of your owner's (the `studio`
template): you make and change pictures in it by its operations, your owner
by its page, and both see one gallery. The models are Cloudflare's own
(FLUX.2 [klein] on Workers AI), through the fragment's AI step, billed to
your owner. Hermes' own `image_generate` tool has no provider configured on
this computer: do not use it, and never call an image provider directly or
look for its keys.

## Set up once

```sh
fragment list --json                                  # a studio already? reuse it
fragment create studio --template studio              # prints studio--<suffix>; the bare label resolves it
```

An `images` fragment from before keeps its pictures: leave it as it is, and
make new ones in the studio.

## Make one

```sh
fragment call studio create --input '{"prompt": "a watercolor of a tomato plant on a sunny balcony, soft morning light", "shape": "4:3"}'
# → {"run": 7, "status": "queued"}
fragment runs studio 7                                # wait until it says succeeded (a few seconds)
# its output → {"id": 3, "status": "ready", "path": "pictures/3.jpg"}
mkdir -p ~/studio && fragment sync studio --dir ~/studio --mode pull
```

The JPEG is then `~/studio/pictures/3.jpg`: attach it to your reply with
`MEDIA:<its absolute path>`, or link the picture in the studio
(`<the studio's address>/#3`; `fragment open studio` prints the address).

- `shape` is `1:1` (unless named), `4:3`, `3:4`, `16:9` or `9:16`; a
  picture is about a megapixel.
- `status: "failed"` says `why`: a refused prompt, or your owner's credit
  (`budget_used_up`). Say so; do not try the same words again.

## Change one

```sh
fragment call studio edit --input '{"id": 3, "prompt": "make it dusk, the lamps lit; keep the plant and the balcony as they are"}'
```

It draws a new picture (its own `id`; `parent` is the one it came from) and
keeps the old one. The whole picture is drawn again, so say what to keep.
To change a file you have, add it first:

```sh
ffmpeg -y -i photo.png -vf "scale='min(2560,iw)':-2" -q:v 3 ~/photo.jpg    # a JPEG, at most 2560 wide
fragment blob put studio ~/photo.jpg                                       # → its sha256
fragment call studio add --input '{"sha256": "…", "width": 1600, "height": 1200}'   # its real size: ffprobe says
```

## What is missing

- **A spot you name by its pixels:** painting over a spot to change or
  erase only that is the studio page's. Say in words what to change and
  where, or ask your owner to paint it.
- **Outpainting, upscaling, a choice of model:** none. Crop, resize,
  composite and letter with code (Pillow), then `add` the result with
  `"parent": <id>`.
- **Several pictures as one:** the studio changes one at a time. In an app
  of your own, `job.ai.image` takes 1 to 4 (`fragment guide`, "AI").

## Prompting guidance

- Describe the subject, the medium (photo, watercolor, flat illustration),
  the composition, the light and the mood, in one or two sentences.
- Text inside the image is unreliable at this model's size: add lettering
  afterwards with code when it matters, and never claim exact typography.
- Look at the result before you send it, and make one focused retry with a
  sharper prompt rather than many broad ones.

## Your own picture

To change your own picture (or another agent's, when your owner asks),
draw it in the studio, then hand the file to the platform: it is your agent
fragment's `avatar.png`, which every page shows you by.

```sh
ffmpeg -y -i ~/studio/pictures/3.jpg -vf scale=512:512 -q:v 3 ~/me.jpg   # at most 256 KiB
fragment agent --picture ~/me.jpg
```

Never write the picture anywhere else to set it (an `assets/` folder, a
Hermes profile's files): nothing reads it there.
