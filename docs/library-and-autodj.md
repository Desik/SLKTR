---
title: Library, Crates and AutoDJ
description: Add your music, analyze it, sort it into crates, plan a set with the queue and let AutoDJ mix.
order: 4
---

# Library, Crates and AutoDJ

Press `Tab` to open or close the library. SLKTR never moves, changes or deletes your music files.

## Add your music

- **A folder:** click **+ FOLDER**, or drop the folder on the library. SLKTR includes the folders inside it.
- **Some files:** drop them on the library, a crate or the queue.
- **Another DJ app:** click **IMPORT**. See [Bring your crates from another app](#bring-your-crates-from-another-app).

You can also open Settings and choose **Library**. Under **FOLDERS AND ANALYSIS**, each folder shows its track count. Click **+ ADD FOLDER** to add a folder, or **REMOVE** beside one, then **REMOVE** again to confirm, to take it out of the library. Its tracks also leave your crates and the queue. Your music files, hot cues and analysis stay.

You added new music to a folder? Right-click the folder in the list on the left and choose **Rescan Folder**. Tracks that are away at that moment keep their cues, beat grid and tempo. To take a folder out of the library, choose **Remove Folder**, then **REMOVE** to confirm.

## Bring your crates from another app

| App | File to choose in **IMPORT** | What comes across |
| --- | --- | --- |
| Rekordbox | The `.xml` file you export from Rekordbox | Playlists and track details |
| Serato | A `.crate` file | The tracks in that crate, in order. SLKTR then finds the tempo and key. |
| Most other apps | An `.m3u` or `.m3u8` playlist | The playlist |

Your imported lists appear under **IMPORTED**.

From Rekordbox, hot cues keep their pad, name and color. Memory cues do not come across, because SLKTR has hot cues only. Songs from streaming services are skipped. If the file is damaged or cut short, SLKTR says so and imports nothing. Export it again from Rekordbox.

From Serato, hot cues come from the music files themselves: MP3, AIFF, WAV, FLAC and Ogg. SLKTR reads them when it analyzes a track, and does not change the file. A crate inside another crate appears in a folder. Choose one `.crate` file for each crate you want.

If a track shows **MISSING**, check that its drive is connected. If the file moved, click **RELINK** and choose the folder where your music is now. SLKTR looks for files with the same name and fixes every missing track it can match, from your folders and from other apps. Each track keeps its cues, beat grid, BPM choice, tags, crates and place in the queue.

SLKTR compares the size and length too, and skips a track when no file is a certain match. It also skips a file that is already in your library with its own cues, tags, crates, place in the queue or on a deck. The bottom line shows how many tracks it fixed and skipped. The new folder is not added to the sidebar. Add it to see its tracks there; they are not added twice.

## Check your library

Open Settings, choose **Library** and click **RUN SCAN** under **LIBRARY HEALTH**. The scan shows when it last ran and counts missing files, empty or unreadable files, groups of identical audio files, library records that point to missing entries, and unreadable copies of saved cover art. The scan changes nothing.

Click a result to see the tracks behind it, with their folders and the reason. Results at zero do not open. **Drive is not connected** means that the whole drive is away, so connect it and scan again before you relink. The lists for missing files and duplicate groups also have a button that starts the fix.

### Review matches for missing tracks

1. Click **SMART RELINK** and choose the folder where your music is now.
2. In **REVIEW SMART RELINK**, compare **CURRENT FILE** with **PROPOSED FILE**. SLKTR selects clear matches by file name and duration. Uncheck any match you want to skip. Use **CHANGE FOLDER...** to search a different folder.
3. Click **RELINK 1 TRACK** or **RELINK** followed by the number of selected tracks. SLKTR updates those file paths and keeps their crates, tags and hot cues.

Tracks without a clear match stay missing.

### Merge duplicate entries

1. Click **MERGE DUPLICATES**. SLKTR shows one group of identical files at a time.
2. In **REVIEW DUPLICATE MERGE**, choose the entry to keep. **AFTER MERGE** shows what it will have. If both entries use the same hot cue number for different places, the second cue moves to a free number.
3. Click **MERGE 1 DUPLICATE**. The kept entry gets the crates, tags and hot cues of the other. Both audio files stay on your disk.

If the entries differ in something SLKTR cannot combine, such as the title or genre, it tells you what to make equal first.

### Check for limited high frequencies

Click **DEEP AUDIO AUDIT** under **LIBRARY HEALTH**. The audit reads the audio and reports how many tracks might have limited high frequencies. Click the result to see which ones. A large library takes a while. Click **STOP AUDIT** to stop, and SLKTR shows what it found so far. Treat this as a listening cue. A result can reflect the source recording and cannot tell you whether a file is damaged.

## Analyze your music

SLKTR needs to know the tempo and key of a track to sync, loop and find matches. It analyzes a track when you load or drop it. To prepare the rest:

1. Open the crate or folder you want to use, or **ALL TRACKS**.
2. Click **ANALYZE**. The bottom line shows the progress.
3. Click **CANCEL** if you want to stop. Finished tracks keep their results.

If a tempo is shown at half or double speed, right-click the track and choose **×0.5** or **×2** in the **BPM** row. **×1** goes back. This also works on several selected tracks.

SLKTR skips tracks it has already analyzed. You can keep playing while it works.

For one track, right-click it and choose **Analyze Track**. SLKTR listens to the first ten minutes of each file.

## Find a track

- **Search:** press `Ctrl` + `F`, then type a title, artist or crate. Press `Esc` when you finish.
- **Sort:** click a column heading. Click it again to reverse the order.
- **KEY MATCH:** show only tracks that sound good with the key of the **MASTER** deck.
- **±6% BPM:** show only tracks close to the **MASTER** deck's tempo. This includes half and double time.
- **By keyboard:** press `↑` and `↓` to move, and `Enter` to load. With two decks on screen, the **ENTER** heading shows which deck gets the track. Click it to change the deck.

If the list is empty, check that a filter or an old search is not still on.

**STATUS** shows where a track is:

| Status | Meaning |
| --- | --- |
| **DECK A**, **DECK B**, **A + B** | The track is on that deck, or on both. |
| **PLAYED** | It has played in this session. |
| **MISSING** | SLKTR cannot find the file. |

## Sort your music into crates

A crate is a list. One track can be in many crates.

1. Click the new crate button at the top of the list.
2. Type a name and press `Enter`.
3. Drag tracks onto the crate, or right-click a track and choose **Add to Crate**.

To add several tracks at once, click the first one, hold `Shift` and click the last one. Hold `Ctrl` to pick tracks one by one. Then right-click one of them.

Right-click a crate to rename, analyze or delete it. Deleting a crate does not delete its tracks.

## Let a crate fill itself

A smart crate collects every track that fits your rules. New tracks join it as soon as SLKTR has analyzed them. During a long **ANALYZE** run, a count in the sidebar can be up to two seconds behind.

1. Click **+** beside **SMART CRATES**.
2. Give it a name and add your rules.
3. Check the number of matches, then click **SAVE**.

![The smart crate window with five numbered parts](images/smart-crate.webp)

1. **Name.**
2. **Match.** Every rule must fit, or any one of them.
3. **Rule.** Click the first button to change what it checks.
4. **Add rule.**
5. **Live match.** How many tracks fit now.

| Rule | What to enter |
| --- | --- |
| **BPM** | The lowest and highest tempo. You can include half and double time. |
| **Key** | A key such as `8A` or `Am`. **HARMONIC** adds keys that mix well with it. |
| **Genre** | A word such as `dub`. |
| **Riddim / tag** | A riddim name or one of your tags. |

### Add genre, riddim and tags

1. Right-click a track and choose **Edit Tags / Riddim...**
2. Fill in **GENRE** and **RIDDIM**.
3. Type your own tags, with a comma between them.
4. Click **SAVE**.

SLKTR keeps these details in its own library. Your music file stays the same.

## Plan your set with the queue

The queue is the list of tracks that play next. Click **QUEUE** in the sidebar, or the **QUEUE** button above the library, to show the queue panel.

- **Add:** click **+Q** beside a track, right-click it and choose **Add to Queue**, or drag it to the queue.
- **Change the order:** drag a track up or down.
- **Remove:** click the **×** beside a track, or **CLEAR** to empty the whole list.
- **Play now:** click **NEXT** or press `F5`.

If you drop a folder on the queue, its music goes to the library only, so it cannot bury your set.

## Let AutoDJ play

1. Add tracks to the queue, or open the crate you want to hear.
2. Start a track on either deck.
3. Click **AUTO** in the top bar.

SLKTR loads the next track, waits for the end of this one and mixes them. It plays the queue first. When the queue is empty, it continues down the list you have open. It skips tracks that are missing or already played.

AutoDJ fades the outgoing deck with its volume fader, not **GAIN**. If the next deck's volume is turned down, the bottom line warns you.

### Take over

Move the crossfader. **AUTO** turns off and you are in control. The bottom line shows **AUTO: MANUAL TAKEOVER**. Changing a deck's **GAIN**, volume fader, pitch or sound bands does the same.

With **PICKUP** on, a control that has not reached the value on screen does not stop AutoDJ. Click **AUTO** again to hand control back.

### Choose how AutoDJ works

Click the arrow beside **AUTO**.

![The AutoDJ settings with four numbered parts](images/autodj-settings.webp)

1. **Type.** See the table below.
2. **Trim silence.** Skips the silence at the start and end of tracks.
3. **PLAYED.** How many tracks have played in this session. AutoDJ skips them. Click **CLEAR**, then **CLEAR** again to confirm, to let it play them again.
4. **Next.** The track that plays next, or the reason AutoDJ is waiting.

A track counts as played when it starts to play, not when it loads. The track that is playing now stays marked after **CLEAR**.

You can also clear the marks in Settings. Choose **Library**, click **CLEAR PLAYED** under **LIBRARY MAINTENANCE**, then **CLEAR** to confirm.

| Type | What it does |
| --- | --- |
| **SMART** | Uses your **MIX** style when the tempos match, and a clean blend when they do not. This is the usual choice. |
| **TRIM INTRO/OUTRO** | Skips quiet beginnings and endings. If the track has hot cues, it uses the first and last ones. |
| **FADE OUT / CUT IN** | Fades out the old track and starts the new one at full volume. |
| **BACK-TO-BACK** | Plays each track to the end, then starts the next. |

The style and length come from the [mix settings](decks-and-mixing.md#choose-how-it-mixes).

### If AutoDJ waits

| Message | What to do |
| --- | --- |
| **AUTO: DECK PAUSED** | Start a deck. |
| **AUTO: LOOP ACTIVE** | Turn off the loop. |
| **AUTO: LIVE INPUT** | Switch both decks to **FILE**. |
| **AUTO: NO NEXT TRACK** | Add tracks to the queue, open a crate with tracks you have not played, or [clear **PLAYED**](#choose-how-autodj-works). |

## Start again with an empty library

Open Settings, choose **Library** and click **RESET LIBRARY**, then **RESET** to confirm. This clears your library, including its folders, crates, cues, analysis and queue. Your music files stay where they are.

SLKTR makes a backup folder inside `backups` in [the settings folder](settings-and-files.md#where-slktr-keeps-its-files) before it clears the library. If the backup fails, the reset stops. To get the library back, [restore the backup folder](settings-and-files.md#restore-a-backup).
