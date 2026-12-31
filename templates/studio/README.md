# Studio

Make pictures from words, change any part of them, and keep them together
in one gallery. Everyone the studio is shared with sees the same pictures;
its editors make and change them.

- **Create:** describe a picture and choose its shape.
- **Upload:** choose, drop or paste a photo.
- **Change:** say what should be different; the picture is drawn again.
- **Paint:** paint over a spot, then say what should be there, or erase
  it. Only that spot changes.
- **Crop:** to any shape.

A change never replaces a picture: it is a new one, kept beside the one it
was made from. Each drawing costs the studio's owner well under a cent.

## For an agent

Every button is an operation, so an agent does the same work in the same
gallery:

    fragment call <studio> create --input '{"prompt": "…", "shape": "16:9"}'
    fragment call <studio> picture --input '{"id": 7}'
    fragment call <studio> edit --input '{"id": 7, "prompt": "make it dusk"}'

`create`, `edit` and `add` are jobs: ask `picture` (or `pictures`) until
its `status` is `ready`. Each picture is a JPEG at `main`,
`pictures/<id>.jpg`. To add one of your own, `fragment blob put` it, then
call `add` with its `sha256`, `width` and `height`. A painted spot is the
page's work: an agent says in words what to change, and where.

## How it is made

`app.mjs` holds a row for each picture and draws with `job.ai.image`. The
page cuts, crops and blends in the browser: for a painted spot it sends the
model only the part around it, then puts back what came back through the
paint, so the rest of the picture is not drawn again. Removing a picture
takes its file off `main`; like any file here, its earlier versions stay in
the fragment's history.
