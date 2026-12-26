# First-run examples

A new workspace gets a welcome note and one editable example per editor under
`Getting Started/Examples`. Settings imports missing files without overwriting existing work.
The manifest in `public/onboarding/manifest.json` lists the assets and their destinations.
The welcome note links to each file and uses a still of the FLUX animation. No movie is bundled.

## Editing the samples

The seven YAML recipes here use commands from the editors pinned in `kits/kits.lock.json`.
Fetch those editors and build into a temporary directory to review the result. CI builds all of
them on every change, so a recipe whose command or parameter a new editor no longer has fails there.

```sh
node scripts/fetch-kits.mjs
node scripts/build-starter-project.mjs --out /tmp/kition-examples
node scripts/build-starter-project.mjs motion --out /tmp/kition-examples
```

Omit `--out` to write the scripted files in `public/onboarding/project/`. The other nine
files are editable originals in that directory. Keep the FLUX scene packaged with its meshes
and texture. Verify the Faceplate material and the exploded view at frame 183 after reopening.
Use the same filename in the manifest, the welcome note and the editor.

## Sources

The FLUX recording deck and its cover are original Kition artwork. The other examples
come from [Kition Showcase](https://github.com/KitionAI/kition-showcase/tree/ed9b7ef335a2c967b125d9c7cfe8a32660c3b12c)
under the [Apache License 2.0](../../LICENSE). The recipes adapt the commands to the
current document formats, including the editable bookshop sign, magazine fonts, sales
filters, film markers and animation timing.

| Example | Showcase source | Maintained as |
| --- | --- | --- |
| Release plan.md | `note/release-plan-review` | Document |
| Sales pipeline.ktable | `table/b2b-sales-pipeline` | [table.yaml](table.yaml) |
| Product roadmap.kboard | `board/notes-app-roadmap-2027` | [board.yaml](board.yaml) |
| Quarterly report.docx | `doc/quarterly-business-report` | Document |
| Revenue and margin.xlsx | `sheet/revenue-margin-combo` | Document |
| Introducing Kition.pptx | Kition's own deck | Document |
| Review notes.pdf | `pdf/reviewed-quarterly-report` | Document |
| Home energy.html | `html/home-energy-dashboard` | Document |
| Neon type.psd | `photo/retro-80s-extruded-title` | Document |
| Corner bookshop.kvector | `vector/isometric-corner-bookshop` | [vector.yaml](vector.yaml) |
| Tideline magazine.klayout | `layout/tideline-magazine-feature` | [layout.yaml](layout.yaml) |
| Sales dashboard.kdesign | `design/sales-analytics-dashboard` | [design.yaml](design.yaml) |
| Six places.kfilm | `film/six-places-beat-montage` | [film.yaml](film.yaml) |
| Ringed planet.kmotion | `motion/ringed-planet-3d-title` | [motion.yaml](motion.yaml) |
| Apartment plan.dxf | `cad/two-bedroom-apartment-plan` | Document |
