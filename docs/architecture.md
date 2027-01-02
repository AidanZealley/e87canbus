# Architecture

```text
 laptop                                     car or bench
┌──────────────────────────────┐   USB-C   ┌─────────────┐  K-CAN   ┌──────────────┐
│ app ──────┐                  │◄─────────►│ hub (Pi 4)  │◄────────►│ button pad   │
│           ├─ engine          │  network  │             │  PT-CAN  │ steering     │
│ cancraft ─┘    │             │           │             │◄───────  │ car's units  │
│    car/, investigations/     │           └─────────────┘  F-CAN   └──────────────┘
│                              │   USB serial, one module at a time        ▲
│                              │◄──────────────────────────────────────────┘
└──────────────────────────────┘
```

A module works with the hub and laptop unplugged. The hub works with no modules fitted.

## Who owns what

Every piece of state has one writer. Everything else reads it or asks the owner to change it.

| State | Owner | Notes |
|---|---|---|
| A module's settings | The module | The app reads them, edits a draft and writes it back. None are saved on the laptop |
| Who may send on a bus | The hub | Belongs to one connection and ends with it. Any client may stop it |
| Live traffic, known messages, what buttons can do, profiles for a pad, the open investigation | The engine | One task. The app and `cancraft` both send it commands |
| The countdown under way | The engine | Only which request and when it began. What to do now follows from that and the clock, so every window agrees |
| The fake car on a bench | The engine | The app sends it where the controls are. What the car looks like is the car's own, on `Engine::looks` |
| One conversation with a module | That module's task in the engine | Ends with the cable or the hub connection, so a late answer has nowhere to go |
| What a person is pretending the car says, on a bench | The app's `Bench` | Only what they asked for, such as a target speed. What is being sent now is the engine's |
| Which step or id is being looked at, and what it did | The app's `Hunt` | Reads the recording as it grows and works everything out again. It writes nothing |
| Which pages are open, and where | Each window's `Shell` | A window makes its own view of each page. What those show is in `Shared`, which every window has the same of |
| Where a practice car's controls are | The app's `Practice` | It also runs the car and its hub, inside the app. The car only reads them |
| `car/` and `investigations/` files | The engine | Nothing else writes them while it is running |
| Meaning of a module's settings | `modules/*.toml` | Read by the app and used to generate firmware headers |

## Rules that must always hold

1. Every hub bus starts at `listen`, which is electrically silent. So does a new module, and one whose
   saved settings are damaged. Only its own saved setting lets a module start any higher.
2. F-CAN is never above `listen`.
3. A hub returns to `listen` when the client that asked for more goes away, for any reason.
4. A hub wired into the car never imitates the car's own units, by repeating frames, playing a
   recording or running the fake car.
5. Steering assistance is off unless road speed is current and plausible.
6. A module's button never turns DSC off while DSC is intervening, or when it cannot tell. Nothing
   that may weaken DSC is saved as a function or put on a pad without that check.
7. Lost frames are counted and shown, never hidden.
8. Only a person raises access, in the app. An agent sends only frames a person approved in the open
   investigation, and only while access allows them. The engine enforces this.
9. What is found in a fake car is never saved among what is known about the real one, and its
   recordings say what they are. They are not accepted as evidence about the real one either, and
   nothing found there goes on a real pad. That includes a practice car, a simulated hub and the
   fake car on a bench.

`Access` in `crates/core/src/can.rs` has three levels. `listen` sends nothing, not even
acknowledgements. `modules` may send only our reserved ids. `car` may send messages the car's own
units act on.

## Investigations

An investigation is one sitting with the car: a title, a goal and numbered entries. People and
agents add markers, notes, findings and requests to the same list. An agent asks for something with
`Ask`. The person marks each try against that request, then answers it. Asking with frames asks
permission to send them, and a yes approves exactly those frames until the investigation ends.

A request can carry a `Countdown`. The person starts it, and the engine marks every try and answers the
request in one go when it ends. Until then nothing is written, so stopping one leaves nothing to undo.
One that went wrong is asked again as a new request. The first is then answered "no", which is enough
for its tries not to count.

Some countdowns lead the person along a path as well as saying when. Where the target is follows from
the plan and the clock in the same way, so the path that was shown and the one that the recording is
compared with are one function, `Countdown::target`.

A `Test` says what the right id should have done while something was tried: changed, not changed, gone
where the person was led, or nothing while the car was left alone. Taken in order, the tests narrow down the ids. Which are left
is never saved. `narrow` in the engine works it out from the frames and the entries, for the app and
`cancraft` alike, so the two cannot disagree and a corrected mark or a later test is enough to change
the answer.

Entries are never rewritten, apart from a request being answered and a marker ending. Moving a marker
adds an entry that says when it should have been, and `Investigation::when` is where the two meet.

Each investigation is a folder in `investigations/`, named after the date and title:

| File | Contents |
|---|---|
| `investigation.toml` | Title, goal, entries, approved frames, and counts of frames saved and lost |
| `frames.log` | Every frame, in the text format of `candump -L`, which most CAN tools open |

One that has ended can be opened again and added to. It is then the open investigation like any other,
except that nothing is recorded, tried or sent: `is_recording` is whether it has an end. What was
approved back then is forgotten first.

Both are complete at every moment, so a crash leaves a usable investigation without an end time.
`frames.log` is not compressed: at the most the three buses can carry it grows by about 1.5 GB an
hour, and plain text opens everywhere. `zstd` makes it about five times smaller for keeping.

Changing a bus's access restarts it, which misses a few frames, so the engine notes each change in
the investigation.

All times are microseconds since 1970 by the laptop's clock. The hub's clock has no battery and can
be days out, so the engine corrects it once per connection.

### Playing an investigation to a bench

A person can play a saved investigation to a bench hub, so modules see the traffic that the car
sent. The engine keeps the time and the hub sends. Only buses at `car` are played, so never F-CAN.
Frames that the hub sent at the time are left out, and so are our modules' own ids, because the real
modules are on the bench. Playing ends with the recording, the access or the connection, and never
resumes.

### The fake car on a bench

A person can also have [the fake car](fake-car.md) speak for the real one, so modules can be tried
while the car does something. The engine runs it. It hears everything on the bench, so a button pad
that turns DSC off turns it off in the fake car, which then says so.

Its rules are a recording's: only through a bench hub, only on buses at `car`, and it stops with its
access or connection and never resumes. Either one replaces the other, and `State::stand_in` says
which is speaking.

### Sharing one engine

One process owns these files at a time: the app or, without a screen, `cancraft serve`. It holds a
lock on `investigations/engine.lock`, which the system releases even after a crash. The file holds
the path of the Unix socket where `cancraft` joins. Joining gives the same `Engine` handle as
starting one, so nothing else needs to know which process it is in.

Every engine handle speaks for a person or an agent. The app's speaks for a person and everything
arriving through `cancraft` speaks for an agent, so a command cannot claim to be someone else. An
agent may read a module but not change it.

Each `cancraft` command joins, does one thing and leaves. One that waits for the person stays joined,
so the engine can show whether an agent is listening, and when one was last there.

An agent's repeating frames are part of their approvals. The engine compares what should be
repeating with what it last told the hub after everything it does, so ending an approval, an
investigation or access always ends the repeat. So does another computer taking the bus.

The app's Bench page is how a person repeats frames. Only one of them speaks for the car at a time.
A person and an agent cannot repeat the same message, and whoever started first keeps it. Playing a
recording or starting the fake car ends every repeat of the car's ids, and none can start until it
is over. Our modules' own ids are never played, so those can still be repeated.

## What buttons do

The pad stores the frames themselves, so a new function is a setting and never new firmware.
`car/actions.toml` lists what a button can make the car do. The code calls these actions, and the app
calls them functions. Each says where it came from and how sure we are that it works from a button,
in the same three steps as a known message. Our own modules' commands come from `modules/*.toml`.

`Sequence::validate` in `crates/core/src/action.rs` decides what a button may be given. Saving a
function and writing to a pad both pass through it, so it is the one place that keeps rule 6. It
errs towards needing the check: the DSC mode request, the DTC button and every diagnostic request need
it, except for those known to be harmless. Something a pad already has can always be read and shown.

A function made from a finding starts from the recording. `press::copy` in the engine reads what the id
said during each try and shortens it to the messages of one quick press. It gives the reason instead
when that would make no sense: the id shows a result rather than causing it, or part of it counts. The
form asks for the DSC check on everything new. A person can leave it out, except where rule 6 needs it.

A profile in `car/profiles.toml` is a layout for all of a pad's buttons. It is a document made with
nothing plugged in, and not a copy of a pad. It names functions by their key and holds none of their
frames, so correcting a function corrects every profile, and a function that a profile uses cannot be
removed. It does not include what the pad may send, which is chosen on the pad's own page.

Nothing records which profile a pad has. The Profiles page compares the two whenever it is on screen,
so it is right about a pad that was changed elsewhere. Putting one on is a single request to the pad's
conversation. It writes the buttons that differ, reads them back and then saves once. Anything going
wrong before that leaves the pad with what it had. It is refused while the pad has unsaved changes,
because those would be saved too.

What was found in a fake car cannot go on a real pad, which is one plugged in by USB or on a bench. A
function that is saved about the real car can, so a pad can be changed while the fake car runs on the
bench to answer it. That is not so while practising, where the real one's ids mean something else.
Profiles are the real ones with any fake car but a practice car, so they cannot use what was found
there.

Only a person changes what buttons can do, or a profile, or a pad. An agent proposes a function as a
request in the open investigation, and the person's yes saves it as it was shown. A proposal always
has the DSC check, never claims to work from a button and never replaces a function.

## Module ids on K-CAN

Each module type has a node number from 1 to 15 and four ids:

| Id | Direction | Use |
|---|---|---|
| `0x700 + node` | From the module | Announcement, once a second |
| `0x710 + node` | To the module | UDS requests over ISO-TP |
| `0x720 + node` | From the module | UDS responses over ISO-TP |
| `0x730 + node` | To the module | One-frame commands, such as from a button |

No published E9x message uses this range. Confirm that against recordings from this car before a
module goes above `listen` in it.

## Talking to a module

Settings, readings and faults use four UDS services: read, write, start routine and restart. See
`crates/core/src/module/uds.rs`.

- A write takes effect immediately and is lost on restart until `save`.
- `revert` goes back to the saved settings. `defaults` uses the definition file's and leaves the
  module's access alone, because access is not in that file.
- The saved value of a setting, access included, is read at `0x8000` plus its id. So ids in definition files stop below
  `0x7000`, and never reach the ids every module answers.
- The announcement holds a revision, from 0 to 31. It moves when anything in use or saved really
  changes, access included, whoever changed it. It starts from 0 when the module does.
- The module owns its settings. The engine's copy is right for one revision, like a web page and its
  ETag. Once someone has read the settings, a new revision makes the engine read them again. After
  trying a value it knows what one step means, so it updates just that value.
- While the copy may be wrong and cannot be read, the engine shows none of it. That is usually because
  sending to modules is off. It never sends unasked when the hub would refuse, and never shows a
  failure nobody asked for.
- Access is a setting too. Over K-CAN a module can be told to be silent, but only USB can undo that.
- One laptop talks to a module at a time. The hub ensures it, because only one client may send.
- The laptop sends eight frames of a long message, then waits for the module. That bounds what the
  hub's CAN controller has to hold.
- Over USB the same messages travel as text lines beside the debug log. See
  `crates/core/src/module/usb.rs`. One module on a desk needs no hub and no CAN bus.
- Firmware is flashed over USB only. K-CAN would take several minutes.
- A built file says which module it is for and its version, from the same constant the module
  announces. The engine reads that from the file, and installs nothing that names another module.
- Every ESP32 board looks the same over USB, so a board is asked what it is. One that does not answer
  is shown as silent, which may mean blank.

An alone-on-the-bench CAN bus needs two active nodes, because something must acknowledge each frame.
A hub at `listen` does not.

## Adding a module

1. Add `modules/<name>.toml` with a new `type` and `node`.
2. Write its firmware in `firmware/<name>/`, using the shared library. Its `main.cpp` holds its
   version and defines `esp_app_desc` from it, or the engine will not install it.

The app shows its settings, readings, faults and version with no app changes, and the button pad can
target its actions. A custom screen is worth building only when the standard one is awkward, as it is
for the steering curve and button mapping.

## The hub connection

One JSON value per line over TCP, defined in `crates/core/src/hub.rs`. A client says hello, pings
once a second, and is treated as gone after three seconds of silence.

## The hub's buses

`crates/hub/src/socketcan.rs` uses Linux's own CAN support, with an interface per bus named `kcan`,
`ptcan` and `fcan`.

- `listen` is the controller's listen-only mode. Changing it means taking the link down, setting it up
  again and bringing it back, which takes a few milliseconds.
- A link is up only while the hub has it open. Anything that goes wrong closes it, so a bus is
  listening, doing what a client asked, or off.
- A bus that disappears or switches itself off after too many errors goes back to `listen`, and the
  client that had it is told. It never starts sending again by itself.
- Frames carry the kernel's own receive time. Frames the hub sent come back once they are really on
  the bus, and only then count as sent.
- Losses are the sum of what the controller, the kernel and the hub's own connection dropped.

`/etc/cancraft-hub.toml` holds the hub's name and whether its role is `car` or `bench`.
