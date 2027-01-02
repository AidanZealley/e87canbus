# Finding messages together

A person in the car and an agent in a terminal share one investigation. The person presses things
and answers on screen. The agent asks, compares and records. Both see the same traffic, markers,
highlights and known messages.

## Starting

1. Plug the hub into the laptop and open the app. Wait for it to name the hub.
2. On the Investigations page, name what you want to find and press **Start**. Everything is recorded
   from then on. Press **Copy prompt** and paste it into an agent started in the project folder. It
   tells the agent what you want to find and to read this page.
3. Keep the car's state steady. Ignition on with the engine off is best, because fewer values move.

Listening is electrically silent, so the hub cannot affect the car until you allow sending.

To learn without a car, choose **Practise finding messages** when no hub is connected, or under the
hub's name at the top left. It is a parked car with buttons, a steering wheel, an accelerator and a
fan along the bottom of the app, and everything else it has on the **Fake car** page. Each is hidden
in ids that are different every time, so neither you nor the agent can know them beforehand.
**Practice car**, beside the controls, can show the answers. Names you save there are never mixed
with your real car's. It is [the fake car](fake-car.md) with its ids hidden, so it behaves as a real
one is thought to.

Leave at least four seconds between tries, in any car, and not the same time after each. Some
messages, such as the key's, are only sent while you press something, and it takes three seconds
without one to be sure that it had stopped. Others count all the time, and an even beat can fall in
step with them.

Without the app, leave `cancraft serve` running instead. Nobody can answer requests then, so the
agent asks in the conversation, uses `cancraft mark "held DTC" --seconds 3` while you do it, and then
makes a test of that.

If `cancraft` is not installed, `cargo run -q -p cancraft-cli --` does the same. `cargo install
--path crates/cli` installs it.

## What the page shows

Every line is an ID, and they all start on the left. Each test is an upright, named at the top, and
the IDs that did something else there fall away. The lines that reach the right are still possible.

| Name | What it means |
|---|---|
| **Quiet time** | Nothing was touched. Whatever changed does so by itself, and that part of it is ignored |
| **Try** | You did the thing, so the right ID changed |
| **Decoy** | You did something else, so the right ID did not change |
| **Sweep** | You kept up with a target, so a number in the right ID went the same way |

Click a test to see what each ID did at the time, with your marks shaded. Click a line or a row to
follow one ID from the start and read why it is still possible or not. None of this changes the
investigation, so look around as much as you like.

If you marked something early or late, drag the bar below its shaded part to where it belongs, and
every test is worked out again. **Put the mark back** returns it to where you made it.

To see something else beside it, right-click any tab and choose **Move to new window**. Its tab comes
back when you close that window.

**New test** asks for quiet time, tries, a decoy or a sweep without an agent, so you can do a whole
search by yourself.

### Being counted in

Most requests come with a countdown. Nothing happens until you press **Start**. Then the app says
**Get ready**, **Hold** and **Let go** in letters large enough to see from the driver's seat, with a
sound each time to hold or let go, and marks every try for you. At the end it is done: there is
nothing else to press.

- **Stop** keeps none of it. The request waits, and you can start again.
- **Do it again**, beside the name of a test, is for when it finished but went wrong, such as a missed
  press. What was tried before stays in the activity but no longer counts.

Only do this parked.

### Following a target

Something that turns or moves, such as the steering wheel or the accelerator, says more when it moves
slowly than when it is pressed. So the app shows a green dot and the path it is about to take. Move
the real thing so that it is always where the dot is. What the two ends mean is written beside them,
such as **Released** and **Halfway down**.

You will be a little late and a little wrong, and that is fine. Every ID is searched for a number that
went the same way, and each one left shows how alike the two were, with the target's path in green
behind it. The path turns back unevenly on purpose. Plenty in a car rises and falls by itself, but not
like this.

For something with settings, such as a fan, the app says which one to set instead, with a sound at
each change.

On the right is everything between you and the agent. The dot is green while it is listening, which
means it will notice what you do or write straight away. If it says no agent is there, copy the
prompt again.

## For the person

- **Let the countdown mark it,** or mark as you press. For that, hold the M key for as long as you hold
  the button, or click **Mark** at the bottom when you start and again when you stop. Both work on
  every page. Being half a second early or late is fine.
- **Three tries, a few seconds apart.** One try proves little, because something else always changes.
- **Do the same thing each time,** and touch nothing else.
- **Say what really happened.** If a try went wrong, press **Could not** and say why.

## For the agent

Start with `cancraft status`. Then, for each question:

1. **Get quiet time.** `cancraft ask "Leave everything alone" --expect quiet --seconds 15`. This is how
   noise is recognised.
2. **Ask for three tries** of one exact action with `--expect change --times 3 --seconds 2`.
3. **Try to prove it wrong.** With `--expect no-change`, ask for a similar action that should not
   change it, such as a neighbouring button. Choose something the car has and that sends a message of
   its own. `narrow` says when nothing at all reacted, and then the test proves nothing.
4. **Check the best candidate** with `cancraft history ID --entries REQUEST`. The data should change
   just after each press and again at each release.
5. **Record it** with `cancraft finding`, and `cancraft highlight` it so the person can watch it
   live.

With `--seconds` the app counts the person in and marks each try, so word the request as something to
hold, such as "Press and hold the DTC button". They choose when to start, and it is answered by
itself at the end. Leave `--seconds` out for anything that cannot be timed. They may also do one again
because it went wrong: the first is then answered "no" and a new request takes its place.

**For anything that turns or moves, use a sweep** instead of steps 2 and 3. The app shows a target that
goes slowly to and fro, and the person keeps up with it:

```sh
cancraft ask "Turn the steering wheel" --expect follow \
    --between "Half a turn left" "Half a turn right" --from-middle --seconds 20
cancraft ask "Press the accelerator gently" --expect follow \
    --between "Released" "Halfway down" --seconds 20
cancraft ask "Turn the fan up and down" --expect follow --settings 1,4,2,6,3 --seconds 4
```

Say exactly how far each end is, and choose ends they can reach slowly and safely where they are
parked. Leave out `--from-middle` for anything that rests at one end. One sweep usually leaves the
value itself and others worked out from it. A second with other ends, or a decoy, tells them apart.
Ask for a sweep first, because a number that is never quite still looks like noise to the other tests.

Each of those is a test. Every try at it rules out the ids that did something else, and the command
prints how many are left and what they did. `cancraft narrow` prints it again. The person sees the
same steps, so say with `--why` what each one is for. They may be learning.

If the person marked something you had not asked for, `cancraft test change ENTRY` makes a test of it
afterwards. `cancraft mark "opened the door" --at 12.5 --seconds 2` marks something they tell you about
later. When nothing is left, look at each try with `history` before asking for more: one mark made late
is enough to rule out the right id. `cancraft move ENTRY --by -0.8` puts it right. Say why in a note,
and never move a mark only because it makes a favourite fit.

**Stay with them.** `cancraft ask` returns when they answer, or when they write to you instead. At
any other time keep `cancraft next` waiting. It returns as soon as they finish a try, answer, write
something or end the investigation, and prints the command to carry on with so nothing is missed or
told twice. Reply with `cancraft note`, because they are looking at the app and not at your chat.
Say briefly what you see and what comes next.

To ask them something, such as what a light on the dash did, use `cancraft ask` with nothing but the
question.

Ask for one thing at a time, in words that need no CAN knowledge. The person may be in a dark car
with one hand free.

### Reading the result

```text
142 ids heard. Left after each step:
    test 3 quiet, 1: 142
    test 5 change, 1 (marker 6): 11
    test 5 change, 2 (marker 7): 3
    test 5 change, 3 (marker 8): 2
kcan:0x316 DTC button (never otherwise)
    byte 0 mask 01: 00→01→00, 00→01→00, 00→01→00
ptcan:0x19E unknown (2 times otherwise)
    byte 1 mask 04: 00→04 stayed, 04→00 stayed, 00→04 stayed
```

- `00→01→00` changed and went back, like a button being held.
- `00→04 stayed` changed and remained, like a mode being switched. Alternating values mean a toggle.
- "only sent during the tries" means the id is silent until something happens.
- Ids that also change at other times come last and need more doubt.

A sweep prints the number that followed instead of bits that changed:

```text
ptcan:0x0C8 unknown (97% alike, 0.3 s behind)
    signal: start = 8, length = 16, order = "little", signed = true
```

- Over 95% is a good match for a human hand. Under 90% is ruled out.
- Being further behind than the rest suggests a value that is filtered, or worked out from another.
- "the other way round" means that it falls as the target rises.
- The second line goes straight into a `[[message.signal]]` below. Its scale and unit are still unknown:
  find them by asking for two positions the person can measure. The person can also do this themselves,
  as below.
- To measure a position, ask them to go there and stay, such as one whole turn each way, then read the
  id with `cancraft trace ID` while they hold it. Far apart is best, because a small mistake then
  matters less. The scale is the difference between the positions divided by the difference between
  the numbers.
- Several ids can carry exactly the same number, because one module repeats it for another bus. No test
  tells those apart. Save the one sent most often and name the others in its notes.
- How long the number is may be a byte out, as the lowest bits of a value say little. Look at the bytes
  beside it with `history`.

Quiet time rules nothing out by itself. It shows what changes all the time, which is then ignored.

`cancraft compare 6 7 8` compares some tries by themselves and adds nothing to the investigation. With
one try it shows everything that happened only then.

The numbers can shift a little as you go on, because noise is judged over the whole recording.

When nothing is found:

- Look at `cancraft compare --all` in case the signal shares an id that is always changing.
- Ask for longer holds. An id sent once a second can miss a short press.
- Check `cancraft status` for lost frames.
- Consider that the action may not appear on CAN. Some switches are wired straight to what they work.

### Adding a known message

The person can name an id on the Traffic page. After a sweep, choose an id in the picture and press
**Save this value…**, which fills in where the number is. To find its units, hold the car at something
you can measure, such as the wheel straight ahead, type what it really is and press **Use as first**.
Then move it well away, type what it is there and press **Work it out**.

For an agent, `cancraft message save` reads the same
TOML as `car/messages.toml`:

```sh
cancraft message save <<'END'
[[message]]
bus = "kcan"
id = "0x316"
name = "DTC button"
confidence = "likely"
notes = "Bit 0 is set while the button is held."
evidence = ["2027-01-02-dtc-button"]

[[message.signal]]
name = "Held"
start = 0
length = 1
END
```

| Confidence | Use it when |
|---|---|
| `reported` | It was published for a related car. Link to where |
| `likely` | It was seen on this car. Name the investigation as evidence |
| `confirmed` | It was repeated on this car and the person agrees |

### Making it something a button can do

A finding about an id on K-CAN has **Make a function…** beside it. The form starts with one short press
copied from the recording, and says why when there is none to copy. Check it and give it a name. It
can then be chosen for a button on the Profiles page.

It is `likely` at first: the car was seen doing this, and nobody has yet sent it from a button. Once a
pad has done it on this car, choose **Edit…** beside it on the Profiles page and mark it `confirmed`.
The car's own unit keeps sending its message too, so some copies may be ignored.

An agent does the same by proposing it. The person sees what would be sent, and saves it or does not:

```sh
cancraft function copy kcan:0x316 > dtc.toml
cancraft function propose "Press DTC from the pad" < dtc.toml
```

Read what was copied before proposing it, and add a `description` of what it does.

**Check stability control first** makes the pad send nothing while stability control is intervening.
Leave it on unless you are sure what the messages do. Some need it, and then it cannot be turned off.

### Sending

Only a person can allow sending on a bus, on the app's Car page. An agent can send only the exact
frames they approved.

```sh
cancraft ask "May I send this? It asks the pad for its version and changes nothing" --send kcan:711#0322F197
cancraft send kcan:711#0322F197
```

Explain what each frame should do and what could go wrong before asking. `cancraft quiet` stops all
sending at once. Never work around a refusal.

## Afterwards

**Going through it again.** Press **Open** beside an old investigation, or run `cancraft reopen NAME`. The
page is as it was, and everything can still be looked at, tested, noted and found. Use **Copy prompt**
to have an agent go through it with you. Anything you marked without being asked can be made a test
with **Use as a try** or **Use as a decoy**. Nothing can be tried or sent, and the recording never
changes. What is added says so. It closes when you press **Close** or start another.

Each investigation is a folder in `investigations/`, which Git ignores because **recordings can
contain the car's VIN**. Never commit one or paste raw frames from one into a public place.
`frames.log` opens in SavvyCAN and anything else that reads candump logs.

On a bench hub, **Play** on the Investigations page sends a recording to your modules as if the car
were there. It says which buses it will be played on, as only those allowed the car's messages are.

`cancraft investigations` lists them, and `log`, `narrow`, `compare` and `history` take
`--investigation NAME`, so an old recording can answer a new question without the car.
