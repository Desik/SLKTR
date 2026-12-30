---
title: Test Your Equipment
description: Check SLKTR with your own interface, controller, headphones and turntables. SLKTR guides you one step at a time and measures what it can.
order: 14
---

# Test Your Equipment

SLKTR can check itself with your own interface, controller, headphones and turntables. It tells you what to do, one step at a time. It measures what it can and asks you about the rest. You can stop at any time and continue later. Run the tests [inside SLKTR](#test-inside-slktr) or from [the command line](#test-from-the-command-line). Both save the same results, so you can stop in one and continue in the other.

**Do not run these tests during a set.** Some of them stop the sound or make loud changes.

## Test inside SLKTR

1. Turn your speakers and booth monitors down.
2. Click **SETTINGS** (`≡`), choose **Diagnostics**, then **Assisted Test**.

![The Assisted Test page with six numbered parts](images/settings-assisted.webp)

1. **Safety warning.** Read it before you start.
2. **What to test.** **All**, **Audio**, **MIDI**, **Vinyl**, **Library** or **Platform**.
3. **Start.** Makes a safety copy of your settings, then runs the chosen tests. **Resume** appears beside it when a test was stopped.
4. **Open reports folder.** Shows the saved results and reports.
5. **Refresh.** Reads the results again.
6. **Tests.** Each shows its last result. Click one to run only that test.

Then follow each step. The buttons change with the step:

| Button | What it does |
| --- | --- |
| **Done** | You did what the step asks. |
| **Yes, change it** | Lets SLKTR change a setting for the test. It puts it back afterwards. |
| **Pass** / **Fail** | Answers a question about what you see or hear. |
| **Not sure** | Use it when you cannot tell. The test then cannot pass. |
| **Retry** | Tries the step again. |
| **Skip** | Leaves the step out. |
| **Stop & Resume later** | Puts back what the test changed and keeps your place. |
| **Go to console** | Closes Settings so you can use the decks. The test keeps running. The status bar shows the next step. |

If you close SLKTR during a test, it puts back what the test changed. If something stays changed, **Assisted Test** lists it. Click **Restore** to put back the setting from before the test, or **Keep mine** to keep it as it is now.

At the end of a test you can write a note for the report. Do not put names or folder paths in it.

## Test from the command line

1. Turn your speakers down.
2. Start SLKTR and wait until you see the decks.
3. Open the folder that holds SLKTR. On Windows, right-click an empty place and choose **Open in Terminal**.
4. Type this and press `Enter`:

```powershell
.\slktr-cli test
```

On a Mac or Linux, open a terminal in the folder and type `./slktr-cli test`.

SLKTR shows the equipment it found and asks about the rest, such as a turntable. Then you choose a test from the list. It also shows which tests are not possible now, and what they need. The next time, SLKTR shows the answers you gave before and asks once if they are still right.

## What you will see

This is the start of the test for a turntable that is unplugged. Lines that start with `>` are what you type, followed by `Enter`.

```text
TURNTABLE UNPLUGGED AND BACK                                       Test 1 of 1
Unplugs the timecode interface in ABS and in REL, plugs it back into the same
port, and checks that the deck follows the record again.

First, a safety copy of your settings and MIDI mapping: done.

Step 1 of 8
Load a track on Deck A. Set Deck A to ABS (in the mode list at the top of the
deck; first turn on Enable DVS in Settings -> DVS) and play the control record.
SLKTR is checking. Press Enter to stop waiting.
  Waiting for Deck A to follow the record in ABS. 45 seconds left
  Deck A follows the record in ABS after 4 seconds.

Step 2 of 8
Unplug the USB cable of your interface.
  Waiting for the interface of Deck A to disappear. 60 seconds left
  The interface for Deck A went away after 5 seconds.

Step 3 of 8
Plug the cable into the same USB port. Leave the record turning.
  Waiting for the interface to come back. 30 seconds left
  The interface came back after 6 seconds.

Step 4 of 8
Wait while the record takes control again.
  Waiting for Deck A to follow the record in ABS. 45 seconds left
  Waiting for Deck A to follow the record in ABS. 30 seconds left
  Waiting for Deck A to follow the record in ABS. 15 seconds left

  THIS DID NOT WORK
  Deck A did not follow the record again within 45 seconds.

  Try this:
    1. Lift the needle and put it down again.
    2. Check that Deck A is still on ABS.
    3. Try the step again.

  r = try again   c = continue   q = stop and save
> r
```

- When SLKTR measures something, you do not have to type anything. It goes on by itself.
- When something does not work, SLKTR shows what to try. Then you can try again, or continue.
- When it asks a question, `?` means that you are not sure. That is a good answer: SLKTR then never says that the test passed.
- Type `q` to stop. Your place is saved. Type `.\slktr-cli test` to continue.

## What SLKTR changes

Some tests change a setting, such as the sound buffer or the isolator mode.

- SLKTR asks before each change and puts your own setting back.
- Before a test, it makes a safety copy of your settings, sound preset, MIDI mapping and presets, and library. It keeps the last five safety copies.
- If you close SLKTR during a test, it puts your settings back. If SLKTR or the terminal stops without closing, SLKTR puts them back the next time it starts, or offers to in the terminal. You can also type `.\slktr-cli test restore`.
- If your sound buffer was on automatic, SLKTR puts it back as a fixed size. To change it, choose the buffer in **Settings**, then **Audio Routing**.
- The **RELINK** test adds three short tracks of its own to your library, and removes them at the end. It does not move or change your own files.

## Results

You can see the results in **Settings**, then **Diagnostics**, then **Assisted Test**, or with `.\slktr-cli test list`. Both ways of testing save them in `equipment-tests/results.json` in [your settings folder](settings-and-files.md#where-slktr-keeps-its-files).

| Result | Meaning |
| --- | --- |
| **Passed** | Every step worked. |
| **Failed** | SLKTR measured a problem, or you said that something was wrong. |
| **Not sure** | A step was skipped, took too long, or you were not sure. |
| **Not tested** | You did not do this test. |

At the end, SLKTR writes a report. You can also show it with `.\slktr-cli test report`. The report stays on your computer. **Nothing is sent.** It has no track names, folders, user name or network addresses, but it does name your interface and controller. Read your own notes before you share it.

If a test fails, you can add the report to an [issue on GitHub](https://github.com/Desik/SLKTR/issues). That helps a lot.

## All tests

To start one test without the menu, use its ID: `.\slktr-cli test run V2`.

| ID | Test | You need | Time |
| --- | --- | --- | --- |
| `A1` | Sound dropouts | an ASIO sound interface | 14 min |
| `A2` | Headphones with the volume down | a headphone output | 3 min |
| `A3` | Changing the isolator mode | nothing extra | 2 min |
| `A4` | Double-click on VOL | nothing extra | 2 min |
| `A5` | Splitter cable | a stereo splitter cable | 2 min |
| `A6` | Dropouts on a chosen output | a Windows sound output chosen by name, not System Default | 14 min |
| `A7` | Dropouts on System Default | Windows with System Default as the sound output | 12 min |
| `M1` | Volume faders | a controller with volume faders | 3 min |
| `M2` | Middle of a band knob | a controller with band knobs | 6 min |
| `M3` | Pickup after a mode change | a controller with band knobs | 5 min |
| `M4` | Older mapping | a MIDI controller, a mapping saved in 0.2.1 or earlier | 5 min |
| `M5` | Load button | a controller with a load button | 3 min |
| `M6` | Bumped fader and AutoDJ | a controller with volume faders | 6 min |
| `M7` | Two controls on one setting | a MIDI controller, two mapped controls that move one setting | 4 min |
| `V1` | Real vinyl on LIVE with RIAA | a turntable on a line input, without a phono preamp | 5 min |
| `V2` | Turntable unplugged and back | a turntable, a timecode control record | 8 min |
| `V3` | LIVE unplugged | a turntable | 4 min |
| `V4` | Record sticker | a turntable, a timecode control record | 5 min |
| `L1` | Load tracks in every way | nothing extra | 6 min |
| `L2` | RELINK a music folder | nothing extra | 6 min |
| `P1` | First start on a Mac | nothing extra | 5 min |
| `P2` | First start on Linux | nothing extra | 5 min |

For dropouts, close other heavy programs first. With **System Default** on Windows, the dropout count is a minimum, because SLKTR cannot see very short gaps there.

## With an AI assistant

An assistant that is connected to [slktr-mcp](cli-and-mcp.md#ai-assistants-slktr-mcp) can guide you through the same tests. It must ask you before each change, and ask you what you hear and see. SLKTR saves who answered. If the assistant answers by itself, the test cannot pass.

SLKTR cannot prove who really answered. It depends on the assistant to be honest.
