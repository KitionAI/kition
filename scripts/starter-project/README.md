# The first-run sample project: Lantern Coffee

A new workspace gets one sample project, `Getting Started/Lantern Coffee/`: sixteen files, one per
kit, that all belong to the same job, opening a neighbourhood café. A person who opens any of them
sees finished work in a real editor, and can ask the agent for one small change to it.

Each file is built from a source here, `<nn>-<name>.yaml`, by `scripts/build-starter-project.mjs`
(the format is in that script's header): the released kit creates the file and runs its own
commands on it, the way an agent does. The built files are in `public/onboarding/project/`.

```sh
node scripts/build-starter-project.mjs                      # every file
node scripts/build-starter-project.mjs 05-budget --previews /tmp/previews
```

`Espresso cup.kscene` is the exception: a `.kscene` names its meshes by asset references and holds
no mesh bytes, and the file `kition mcp` saves leaves them with the process that made them, so the
editor would open a scene with no meshes. The sample is a **package** instead (the meshes beside
the content, `assets/<sha256>`, which the editor reads when it opens the file): the steps of
`16-cup.yaml` run in order on `kition_scene_kit::SceneDocument::create("Espresso cup.kscene",
1920, 1080)` and the result is written with `save_package()`, as the kit's conformance example
writes its fixtures. Check that the file has `assets/` entries (`unzip -l`) before shipping it.

The editors open a file at their own first view, not at the preview's: Design and Board fit the
content, and Scene looks at the origin from 11 m away. Every object of the cup's set is placed
and scaled three times larger (the saucer is about 6.4 units across) so that first view shows the
cup on its saucer.

## The story (every file agrees with this)

| | |
|---|---|
| Business | Lantern Coffee, a neighbourhood café and bakery counter |
| Address | 14 Marlow Street |
| Opening | Saturday 13 March 2027, 8:00; opening weekend 13–14 March |
| Opening offer | A free cardamom bun with any coffee, opening weekend only |
| Hours | Mon–Fri 7:00–18:00, Sat–Sun 8:00–17:00 |
| Space | 84 m² (12 m × 7 m), 28 seats, a counter along the back wall, a window bar on the street side |
| Web, mail | lanterncoffee.example, hello@lanterncoffee.example |
| Tagline | Good coffee, close to home. |

People (invented): Ana Ruiz, owner; Tom Becker, head barista; Mei Tanaka, designer; Sam Okafor,
fit-out contractor; Priya Nair, accountant.

Menu (US dollars): Espresso 3.00 · Flat white 4.50 · Latte 4.75 · Cold brew 4.50 · Pour-over 5.00 ·
Chai 4.50 · Butter croissant 3.75 · Cardamom bun 4.25 · Avocado toast 9.50 · Granola bowl 8.00.

Opening budget, $100,000: fit-out 48,000 · equipment 27,500 · opening stock 6,200 · licences and
permits 3,800 · marketing 4,500 · contingency 10,000. Funded by the owner (40,000) and a bank loan
(60,000). Monthly running costs: rent 4,200 · staff 14,500 · supplies 30% of sales · utilities 900.
First-year sales forecast: $26,000 in the first month, growing to $44,000 by month twelve;
break-even in month five.

Timeline: lease signed 4 January · fit-out 11 January to 19 February · equipment installed 22–26
February · staff hired by 26 February · training 1–5 March · soft opening for neighbours 6 March ·
opening 13 March.

Look: Lantern green `#1f4d3a`, cream `#f4ecdf`, amber `#e0a43a`, charcoal `#26221f`, terracotta
`#c8553d` for one accent. The mark is a small lantern: a rounded body with an amber glow, a cap and
an arched handle, beside or above the words LANTERN COFFEE. Fonts: only the ones the kit bundles.

## The files

| Source | File | Kit | What it is |
|---|---|---|---|
| `01-brief` | `Opening brief.md` | note | The project's front page: goal, dates, tasks, links to the other files |
| `02-tasks` | `Launch tasks.ktable` | table | The launch task tracker: owner, status, due date, phase; grid, kanban and calendar views |
| `03-plan` | `Opening plan.kboard` | board | A mind map of the opening: menu, space, team, suppliers, marketing, budget |
| `04-proposal` | `Loan proposal.docx` | doc | The proposal to the bank: headings, a table of the budget, header and footer |
| `05-budget` | `First-year budget.xlsx` | sheet | Opening costs and the twelve-month forecast, with formulas and a chart |
| `06-pitch` | `Opening pitch.pptx` | slide | Six to eight slides for the landlord and the bank |
| `07-order-form` | `Catering order form.pdf` | pdf | A fillable order form for office catering |
| `08-landing-page` | `Landing page.html` | html | The one-page website: hero, hours, menu, map line |
| `09-poster` | `Opening poster.psd` | photo | The opening-weekend poster, in layers |
| `10-logo` | `Logo.kvector` | vector | The lantern mark and wordmark, with colour and one-colour versions |
| `11-menu` | `Menu.klayout` | layout | The printed menu, on a grid with paragraph styles |
| `12-app` | `Ordering app.kdesign` | design | Two or three phone screens of an order-ahead app, built from components |
| `13-teaser` | `Opening teaser.kfilm` | film | A short teaser cut: titles, a transition, music, the date |
| `14-logo-reveal` | `Logo reveal.kmotion` | motion | The mark and wordmark animating in, a few seconds |
| `15-floor-plan` | `Floor plan.dxf` | cad | The 12 m × 7 m floor plan: walls, counter, tables, dimensions, layers |
| `16-cup` | `Espresso cup.kscene` | scene | An espresso cup on a saucer, lit, for product shots |

Rules for every file:

- It opens finished: nothing is a placeholder, nothing overflows its box, the kit's check reports
  no error.
- It shows what its kit is for (formulas and a chart in the sheet, layers and an adjustment in the
  image, keyframes in the film), not a blank canvas with one shape.
- It is small: under 300 KB where the format allows, the image under 1 MB.
- `try:` in the source is one request a person can type to the agent with the file open, a small
  change to one named thing ("Change the rent in B14 to 4,500"), and the kit has the command for it.
- The text is in English.
