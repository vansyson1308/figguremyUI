# Example prototypes

Five example files show the prototype workflow end to end: screens built from components and
variables, real states reached by interactions, stored scenarios that check them, and a design
context (brief, assumptions, decisions) that explains them. They are original and their data is
synthetic: the places, people, prices and stock figures are made up, there is no backend, and
nothing is sent anywhere.

| File | What it is | Screens |
|---|---|---|
| `examples/signup-flow.figcraft` | "Lớp bơi cộng đồng: đăng ký", a sign-up for a ward's community swimming class (Vietnamese UI, phone, 390×844) | Welcome → Sign-up form → Verify code → Done |
| `examples/pantry-dashboard.figcraft` | "Community pantry stock", a responsive stock dashboard for a neighbourhood food pantry (English, desktop frame designed at 1440×900) | Pantry dashboard, with the Sync toast and Item detail overlays |
| `examples/bike-repair-booking.figcraft` | "Đặt lịch sửa xe đạp", booking a bike repair (Vietnamese titles, English secondary lines, phone, 390×844) | Choose service → Details → Confirm → Booked |
| `examples/gym-for-everyone.figcraft` | "Tập tại nhà", learning a movement and training away from the phone (Vietnamese and English, phone, 390×844) | Learn → Camera → Train → Rest → Summary |
| `examples/swim-signup-directions.figcraft` | Three directions for one task, holding a place in a swimming class (Vietnamese UI, phone, 390×844) | One page · Step by step · Schedule first, each → Done |

Each of the first three also holds its components (below the screens; beside them in the dashboard, which grows
tall at phone width), a `Theme` variable collection (colours whose text pairs pass WCAG AA), text
styles, a collection of prototype state variables, one flow start, five to seven stored scenarios,
three untested assumptions and three or four decisions with the options they rejected, the states its
screens are declared to have where time passes (each linked to what shows it), one required
element of the brief linked to its layers, at stage `converging`. The end states, declared
states, required elements and decisions the builder proposed record who accepted them
(`acceptedBy`, see below).

## Running the scenarios headless

```sh
cargo build -p figcraft-cli
figguremyui-cli mcp   # then, from an MCP client:
#   open_file {"path": "examples/signup-flow.figcraft"}
#   run_scenarios {}            → passed, total, failed and each scenario's steps
#   check_prototype {}          → screens, flow problems (none in these files)
#   check_design {}             → findings at the file's stage (none in these files)
#   simulate_prototype {"start": <frame>, "steps": [...], "image": true}   → a state as a picture
```

or without a client, as the user, with a script for `figguremyui-cli run`:

```json
[{"command": "file.open", "params": {"path": "examples/bike-repair-booking.figcraft"}},
 {"command": "proto.scenario.run", "params": {}}]
```

The scenarios run on the simulator (`proto.simulate`): it follows the player's rules for which
state comes next, not timing, scrolling or devices (each result lists what it leaves out in
`notModelled`), and sends each step to its layer whatever covers it: `hitTest: true` asks whether a
pointer would reach it too, and in the examples it would at every step. A pass says the
prototype reaches that state, not that a person used it.

## What is simulated

- **Typing.** A prototype has no text input. Tapping a field fills it with a sample value (a
  set-variable interaction), and scenarios stand in for typing with `setVariable` steps whose
  notes say what the real control is.
- **The backend.** Codes, bookings and stock numbers are fixed sample values. The dashboard's
  "Simulate a failed sync" toggle stands in for the network failing; its loading state is a toast
  that closes after a delay.
- **Choices** (segments, chips, service cards, the filter, the toggle) are instances whose variant
  is bound to a string variable that the choice's click sets, so the state survives Back.

## The examples

### Sign-up flow (`signup-flow.figcraft`)

A parent or an adult signs up for a beginners' swimming class from a QR code on the pool's
poster. Variables `name_filled`, `contact_filled`, `consent` (booleans), `attempts` (number) and
`error_message` (string, bound to the form's error summary), plus the fields' states.
"Tiếp tục" is a greyed instance (State=Disabled) while consent is off; a tap on it names the box
above it. The hint under it stays (its words change once the box is ticked), so the button doesn't
move. With consent, it checks the fields: missing ones go to `State=Error` with a message under them
and in the summary, `attempts` goes up, and the form stays; otherwise it goes to Verify. The
summary follows the fixes (`error_kind` says what it is about): filling one field changes it to
what is still missing, and it goes once nothing is (ticking the box clears the consent message).
Verify's "Gửi lại mã" opens a toast right under the link, over no button, that closes itself, and
"‹ Quay lại" returns to the form with everything kept. Done is a declared end state.

Scenarios: S1 Happy path · S2 Missing contact shows an error · S3 Back keeps what was typed ·
S4 Resend toast closes by itself · S5 Continue explains itself while consent is off · S6 Fixing
the form updates the error · S7 Confirm without a code says what to type.

Declared states: Sign-up form `error` (the Error summary), Verify code `error` (the Code field
showing `State=Error`, shown by S7), `success` (Done) and `other` "Code sent again" (the toast). Required
element R1: consent to be contacted and to the pool's safety rules, on the Sign-up form, linked
to the Consent text and the Consent checkbox.

### Pantry dashboard (`pantry-dashboard.figcraft`)

The volunteer opens it to decide what to restock, so what is low comes first and is the only
panel: the emptiest shelf at the top, each row with what is left, of how many, and a bar of the
share. The figures of the week are context and stand under it, on hairlines. The row whose detail
is open stays marked, so closing it returns to a place, not to a list. The control that makes the
next sync fail belongs to the simulation and sits with the note that says so, at the end.

![Before and after: four equal cards of numbers over the low-stock list, whose rows each repeat a Low badge; then the list first, sorted by the share left with a level bar per row, and three figures under it](images/m12-dashboard-before-after.png)

One frame that is responsive by auto layout: the header, the figures and the main row wrap,
with fill children and minimum widths, and the frame hugs its height. It keeps its layout from
360 to 1440 px: the three figures share a row from 768 px and stack at 360; the side
panel moves under the list when the frame is narrower than 648 px (the test checks 360, 768, 1024,
1100 and 1440 px in every state). State is a string variable `status` (`loading`, `ready`, `empty`,
`error`) with booleans bound to the visibility of the loading placeholders, the list, the empty
state and the error banner. The dashboard loads after a delay; Refresh and Retry show a syncing
toast that finishes after a delay; "Only out of stock" leads to the empty state (nothing is out
of stock) with "Clear filter"; with "Simulate a failed sync" on, the next sync fails and the
banner keeps the last numbers with Retry. While a count loads, the headline numbers show
placeholders (—). The syncing toast opens at the top, where the presenter's bar never covers it.
Each row opens an item detail overlay that closes on
an outside click or with Close.

Scenarios: S1 Load, then ready · S2 Filter to empty and clear · S3 Error, retry, ready ·
S4 Row detail closes on an outside click · S5 Row detail closes with its button.

Declared states of the Pantry dashboard: `loading` (Loading), `empty` (Empty state), `error`
(Error banner) and `success` (List), each shown by a scenario. Required element R1: when the
numbers were last synced, linked to the Updated text.

### Bike repair booking (`bike-repair-booking.figcraft`)

Three service cards (one selected at a time), then a day and a time as chips with an optional
note, then a summary whose texts are bound to the chosen service, slot, price and note, with
"Đổi" links back to the step that owns each choice, then Booked (a declared end state). A Steps
component shows where the viewer is; Details and Confirm have Back, which goes to the step before
in step order (not back through the history, which after "Đổi" would lead to Confirm). Choose
service is the flow start and has no Back.

Scenarios: S1 Book a tune-up · S2 Change the service from Confirm · S3 Back from Details keeps
the service highlighted · S4 Booked is where the flow ends · S5 Continue waits for a day and a
time · S6 Back after changing the time goes to step 1.

Declared states: Choose service `error` and Details `error` (each screen's hint, which names what
is missing when "Tiếp tục" is tapped too early) and Confirm `success` (Booked). No `empty` state is
declared: nothing in this flow can have nothing to show, so at stage `ready` `states.errorEmpty`
would ask that question of Confirm, on purpose, for a person to answer. Required element R1: the
estimated price on the summary before booking, linked to the Value text of the
estimated-price row on Confirm.

### Gym for Everyone (`gym-for-everyone.figcraft`)

Somebody learns a movement with the phone in the hand, puts it down and trains a few metres away,
and picks it up again to rest. Everything about it is simulated and says so: no camera runs, a tap
on the number stands in for a repetition, the rest clock stands still. It makes no statement about
health. It was made to try the tools on something they were not written for, and showed that
`proto.stress` left every word that comes from a variable as it was; those are changed too now.

- **Learn** is read up close: a drawing of the start and end pose (drawn from strokes in the
  builder), what the movement is for, where the phone has to stand, and training without the
  camera beside training with it.
- **Camera** asks. "Không cho phép" doesn't end anything: the same screen says what still works.
- **Train** is read from across the room: one number (176 px), one cue, two buttons 88 px tall.
  Its four states are counting, paused, out of sight and counted by hand. Out of sight, counting
  stops and the screen says so; nothing is guessed.
- **Rest** adds 15 seconds at a time, sets 3, 5 or 7 repetitions for the next set, goes on or ends.
- **Summary** keeps three groups apart and never adds them up: counted (by the camera, by the
  person), looked at (repetitions the camera saw in full) and not known (times it lost sight, and
  how it felt).

Every word is a variable in the `Words` collection with a value per language, and what differs
between the movements is a variable in `Movement` that points at those words, so language and
movement are two modes that stay chosen wherever the flow goes.

Scenarios: S1 A whole session, with the camera losing sight once · S2 Camera declined, counted by
hand to the end · S3 Lost sight, then counted by hand · S4 Pause and resume keep the count ·
S5 Ending by mistake is one tap away from going on · S6 Language and movement stay chosen after
going back.

**It waits for a person.** The maintainers' acceptance step leaves this file out: its end state, four
declared states, four required elements and three decisions are the agent's proposals, to be
accepted or rejected in the Design context panel. Two of its three assumptions (that the number
and the cue can be read from three metres, and that "Không thấy bạn" reads as being about the camera)
need people, and nobody has tried it yet.

### Swimming sign-up, three directions (`swim-signup-directions.figcraft`)

![The three directions side by side, with a class picked in the last](images/m12-three-directions.png)

One question, three answers to compare: what should a person settle first, everything at once, one
thing at a time, or the time? The original and two alternatives (`design.alternative.create`) show
the same three classes (one is full), ask for the same name and phone number and end on the same
screen.

| Direction | The one thing it changes | Taps to hold a place | What it gives up |
|---|---|---|---|
| One page (the original) | — | 4 | The class and the form compete for the first look |
| Step by step | The same questions, one at a time | 6 | Two more taps; the class is a summary while the name is typed |
| Schedule first | The timetable leads, the fields appear once a class is picked | 4 | The class name is read second; the phone number comes as news |

`design.alternative.compare {"set": "V1"}` measures the rest: what each changed against the original,
what it kept, and which texts wait in another state (`textsInOtherStates`) rather than being left
out. The lanes of the third are the pool's: the float line separates one class from the next, and
is used nowhere else. The builder, an agent, recommends the third **as a proposal** (decision D1): it
rests on an assumption nobody has tested, that the time decides, and the file leaves the choice to a
person. Its seven scenarios walk the same task in each direction, then an empty form, another class
chosen from the last step with the answers kept, and a full class.

## Parts made twice

`design.duplicates` pairs components by what they are made of: the same tree of layers, and the same
bindings or names on it. A look is never a reason (two buttons may be alike on purpose, and how a
pair is painted is listed as a difference). In these files it finds none. Duplicate the Button of
`signup-flow` and round its corners, and it pairs the two; `design.consolidate.preview {"keep": …,
"replace": …, "picture": true}` draws the buttons in use before and after and lists any text, link or
variant that would be lost, and `design.consolidate` refuses while there is one.

## Other widths, longer texts

The two phone examples are drawn at 390 px and the dashboard at 1440 px. `stress_prototype` tries
them at the widths and with the texts their readers bring, on copies:

```sh
#   stress_prototype {"sizes": [320, 360, 390, 430], "texts": ["asIs", "long", "enlarged"], "images": true}
```

As first drawn they passed every check at every width with their own texts, and failed with
others: at 200% text the sign-up's start button was off a 320 px screen that didn't scroll, and
longer or enlarged labels were cut inside the choices. Letting the labels wrap mended that and
split "08:30" over two lines, which the picture showed and a rule now measures
(`text.brokenWord`). The repair that breaks nothing: screens that scroll when they need to, and
rows of choices as wide as their labels that go on to a second line.

![Before and after, at 320 px: the sign-up form with longer texts, whose age choices were cut and now wrap; the bike booking with 200% text, whose days and times were cut and now wrap](images/m12-sizes-before-after.png)

`crates/mcp/tests/it/stress.rs` keeps it so: the phone examples at 320, 360, 390 and 430 px and on
a 320×568 px screen with five kinds of text, the dashboard at 360, 768, 1024 and 1440 px with the
same five and with nothing in it.

## A covered button

`examples/build/covered-button.jsonl` is a small control sheet, not a design: a phone screen where
each button is one situation, with one scenario each. The first six scenarios pass, because a step
is sent to its layer by name, and only the hit test tells them apart
([What a pointer reaches](mcp.md#what-a-pointer-reaches)).

```sh
figguremyui-cli run examples/build/covered-button.jsonl --out covered-button.figcraft
#   run_scenarios {"hitTest": true}
```

![The same tap, ringed, in the app's player: under the notice nothing happens; with the notice moved up the button shows and the tap goes on to the next screen](images/m12-covered-button-player.png)

The Design context panel says it beside "Passed", and "Show it on the canvas" hatches the button
that can't be reached, rings the point that was tried and selects what covers it:

![The Design context panel in Vietnamese beside the canvas, with the covered button hatched](images/m12-covered-button-panel.png)

| Scenario | Situation | `verdict`, `reason` |
|---|---|---|
| Tiếp tục | A notice that reacts to clicks lies over the whole button | contradicted, `covered` |
| Không bị che | Nothing over it | verified, `reached` |
| Che một phần | A badge that reacts covers the middle; both sides are free | verified, `partlyCovered` |
| Lớp trang trí | A tint is painted over it and reacts to nothing | verified, `reached` |
| Bị cắt | Below what a clipping frame inside a clipping frame shows | contradicted, `offScreen` |
| Phải cuộn | Below the first 844 units of the screen | verified, `afterScroll` |
| Sau hộp thoại | Behind an open dialog that is meant to block it; the scenario fails by name too, and the scenario is what needs changing (answer the dialog first), not the design | contradicted, `underOverlay` |

## Rebuilding them

The files are generated, not edited by hand:

```sh
cargo build -p figcraft-cli
python3 examples/build/build_examples.py --cli target/debug/figguremyui-cli --out examples
python3 examples/build/build_examples.py --cli target/debug/figguremyui-cli --out /tmp/x --only pantry-dashboard --shots /tmp/x/shots
```

The script (Python 3, standard library only) starts `figguremyui-cli --no-system-fonts mcp` and
builds each file with tool calls, as an AI agent would; the same binary gives the same bytes. It
stops with a non-zero exit, naming the call and its error, when a tool fails, and when an example
doesn't pass its checks. It needs a `figguremyui-cli` built with craft-fonts (`CRAFT_FONTS_DIR`), since
the files use Inter.

Because the builder is an AI agent, the end states and screen states it declares, the required
elements it lists and the decisions it records are proposals. The script's separate step `accept_as_maintainer()` (on by default;
`--no-accept-as-maintainer` skips it) then accepts them with `figguremyui-cli run`, which acts as the
user. The maintainers' acceptance step stands in for a person's review of these example files; in
your own files an agent's end states and decisions stay proposals until you accept them. An
accepted proposal keeps its author (the builder) and records who accepted it (`acceptedBy: user`),
and the Design context panel shows both ("proposed by Example builder (agent) · accepted by you").
One decision is left as the builder's proposal, as you would find an agent's in your own file: D4 of
`pantry-dashboard.figcraft`, the list before the figures, which nobody has reviewed yet.

`crates/mcp/tests/it/examples.rs` keeps them working: flow check, scenarios, design check (the
`states.*` and `context.requiredMissing` rules included, with no finding at `converging`), the
declared states and required elements, save and reopen, the dashboard at five widths, a missing
font, and an end state that stays a proposal without the acceptance step.
