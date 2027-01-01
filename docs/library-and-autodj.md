---
title: Library, Crates and AutoDJ
description: Add your music, analyze it, sort it into crates, plan a set with the queue and let AutoDJ mix.
order: 4
---

# Library, Crates and AutoDJ

Press `Tab` to open or close the library. SLKTR never moves or deletes your music files. It changes them only if you turn on [cues in music files](#save-cues-in-your-music-files) for a Serato export.

## Add your music

- **A folder:** click **+ FOLDER**, or drop the folder on the library. SLKTR includes the folders inside it.
- **Some files:** drop them on the library, a crate or the queue.
- **Another DJ app:** click **IMPORT**. See [Bring your crates from another app](#bring-your-crates-from-another-app).

You can also open Settings and choose **Library**. Under **FOLDERS AND ANALYSIS**, each folder shows its track count. Click **+ ADD FOLDER** to add a folder, or **REMOVE** beside one, then **REMOVE** in the dialog, to take it out of the library. Its tracks also leave your crates and the queue. Your music files, hot cues and analysis stay.

You added new music to a folder? Right-click the folder in the list on the left and choose **Rescan Folder**. Tracks that are away at that moment keep their cues, beat grid and tempo. To take a folder out of the library, choose **Remove Folder**, then **REMOVE** in the dialog.

## Bring your crates from another app

Click **IMPORT** above the library, or press `F9`. You can also open Settings, choose **Library** and click **IMPORT...** under **OTHER DJ PROGRAMS**.

SLKTR looks in the usual places on this computer and its drives. It looks only when you open this window, and never in folders on other computers. If your library is somewhere else, click **CHOOSE FILE...** or **CHOOSE FOLDER...**

| Program | What to choose | What comes across |
| --- | --- | --- |
| Rekordbox | The `.xml` file you export from Rekordbox | Playlists, track details, beat grids, hot cues and loops |
| Rekordbox USB drive | The drive, or `export.pdb` in `PIONEER/rekordbox` | Playlists, track details, beat grids, hot cues and loops |
| Serato | The `_Serato_` folder, one `.crate` file, or `master.sqlite` | Crates and track details. Cues and loops come from the music files. |
| Traktor | `collection.nml` | Playlists, track details, beat grids, hot cues and loops |
| Engine DJ | `m.db`, in `Engine Library/Database2` | Playlists, track details, beat grids, hot cues and loops |
| VirtualDJ | `database.xml` | Lists, track details, beat grids, hot cues and loops |
| Mixxx 2.3 or newer | `mixxxdb.sqlite` | Playlists, crates, track details, beat grids, hot cues and loops |
| Apple Music or iTunes | The library `.xml` file you export | Playlists and track details |
| Most other programs | An `.m3u` or `.m3u8` playlist | The playlist |

1. Click **REVIEW** beside a library. SLKTR reads it and shows what will change. Nothing changes yet.
2. Choose **MERGE** or **MIRROR**. See the table below.
3. Check the numbers. Click one to see its tracks. **NOTES** tells what does not come across.
4. Click **IMPORT**. SLKTR saves a backup first.

| Mode | What it does |
| --- | --- |
| **MERGE** | Adds and updates. Removes nothing. |
| **MIRROR** | Also removes from SLKTR what this source brought in earlier and no longer has. |

Your imported lists appear under **IMPORTED**. A list that you put on a deck before stays as it is. Your music files are not changed.

You can click **CANCEL** while SLKTR reads. Once it writes the import, you cannot stop it. Click **HIDE** to keep mixing. The bottom line tells you when it is ready.

If the library has music on another computer, SLKTR asks before it opens those files. If a source says **SLKTR cannot read this version**, it cannot be imported.

### What Mirror removes

A red box shows how many tracks, playlist entries and playlists leave SLKTR. Click **SEE TRACKS** to see which ones. The music files stay on your disk.

Mirror keeps a track if you:

- had it before the import, or got it from another import too
- added its folder to your library
- have it in a crate or the queue, or on a deck
- edited it, for example its tags, cues or beat grid
- played it, now or in an earlier session. See [Play history](#play-history).

Before a large removal, SLKTR asks a second time. If SLKTR could not read the whole source, or the source is empty, **MIRROR** is not available.

### Import again

SLKTR remembers your sources under **IMPORTED BEFORE**. **SOURCE UPDATED** means that the library changed since your last import. Click **RE-IMPORT** to add and update in one click. It never removes anything. For **MIRROR**, click **REVIEW**.

**NOT FOUND** means that the file or its drive is away, or that another Rekordbox USB drive now has its letter. **NOT CHECKED** means that the source is on another computer, or that its drive did not answer.

### What to know about each program

- **Hot cues** keep their pad, name and color. A deck shows four. SLKTR keeps the others for your exports.
- **Memory cues** are not shown, because SLKTR has hot cues only. SLKTR keeps them for an export to Rekordbox.
- **Songs from streaming services** are skipped.
- **Serato** keeps cues inside the music files: MP3, AIFF, WAV, AAC, FLAC and Ogg Vorbis. SLKTR reads them and does not change the files.
- **Serato crates** keep their order. A crate inside another crate appears in its folder. A track that is in a crate twice appears twice.
- **A damaged Rekordbox file** imports nothing. Export it again from Rekordbox.
- **Rekordbox USB drives** keep the music on the drive, so the tracks play only while it is connected. SLKTR reads the drive and never changes the Rekordbox files on it.
  - If the drive gets another letter, SLKTR finds it again. Your next import moves its tracks to the new letter, and they keep your edits.
  - If the cue and beat grid files of a track are missing or damaged, SLKTR keeps what it already has and tells you.
  - Drives that have only the newer OneLibrary format are not supported yet. Drives with both formats work.
  - An exact copy of a drive, made with an imaging program, counts as the same drive. Use **MERGE** if you have such a copy.
- **Mixxx:** crates have no order, so SLKTR sorts them by artist and title. Hidden tracks, the Auto DJ list and the history are left out. A library newer than SLKTR knows can be read, but **MIRROR** is not available.
- **Playlists in older text formats** keep accented letters. SLKTR reads an old text type as Western European and asks you to check names with accents.

If a track shows **MISSING**, check that its drive is connected. If the file moved, click **RELINK** and choose the folder where your music is now. SLKTR looks for files with the same name and fixes every missing track it can match, from your folders and from other apps. Each track keeps its cues, beat grid, BPM choice, tags, crates and place in the queue.

SLKTR compares the size and length too, and skips a track when no file is a certain match. It also skips a file that is already in your library with its own cues, tags, crates, place in the queue or on a deck. The bottom line shows how many tracks it fixed and skipped. The new folder is not added to the sidebar. Add it to see its tracks there; they are not added twice.

## Take your crates to another app

1. Click **IMPORT** above the library and choose **EXPORT**. Or open Settings, choose **Library** and click **EXPORT...** under **OTHER DJ PROGRAMS**.
2. Choose **EVERYTHING**, or **CHOOSE CRATES** and mark the ones you want.
3. Choose the format and where to save it.
4. Read **LEFT OUT**. It names what the other program will not get. Rest the mouse on a line to see all of it.
5. Click **EXPORT**.

| Format | What it makes | In the other program |
| --- | --- | --- |
| **REKORDBOX XML** | One file | Import it as an XML library in Rekordbox. |
| **SERATO** | Crates in the `_Serato_` folder you choose | Open Serato. The crates are there. |
| **TRAKTOR NML** | One file | Import it as a collection in Traktor. |
| **M3U8** | One playlist for each crate | Most programs can open it. |

For **M3U8**, choose **RELATIVE** if you move the music and the playlists together, for example on a USB drive. Otherwise choose **FULL**.

If something with the same name exists, the button says **REPLACE**. SLKTR never replaces a Traktor collection that it did not make.

**Close Serato before you export to it.** Serato can write its own crates over the new ones.

### Bring back a replaced Serato crate

SLKTR copies your Serato crates before it replaces them. If a copy fails, it replaces nothing. After the export, click **Copies of the replaced crates** to open the folder.

The copies are in `backups` in [the settings folder](settings-and-files.md#where-slktr-keeps-its-files), in a folder named `SLKTR-serato-crates-<date and time>`.

1. Close Serato.
2. Open the folder with the date you want.
3. Copy the `.crate` file to `Subcrates` in your `_Serato_` folder. Replace the file there.

SLKTR keeps every copy. Delete old ones yourself if you do not need them.

### Save cues in your music files

Serato keeps hot cues and loops inside the music files. **Cues in music files** is off each time you open the window. Turn it on if you want Serato to show your SLKTR cues.

**This changes your music files, and SLKTR cannot undo it.** A SLKTR library backup does not hold your music. Copy your music first.

- SLKTR tells you how many files change and asks once more.
- A SLKTR cue replaces the Serato cue in the same slot. Other slots stay.
- It works with MP3, AIFF, FLAC and Ogg Vorbis. WAV, M4A, AAC and Opus files are left alone, and so are files on a deck.
- Only tracks in the crates you export are changed.
- If you cancel, finished files keep their new cues. The other files stay as they were.

The last page shows the result for each file.

## Copy crates to a USB drive

1. Open **IMPORT AND EXPORT**, choose **EXPORT**, and set **Export to** to **USB DRIVE**. Choose everything or select crates.
2. Check the drive name and free space. Use **SEARCH AGAIN** if the drive is missing. SLKTR leaves out the system drive. A fixed external disk must be identified as USB.
3. M3U8 playlists come with the music. Choose **REKORDBOX XML**, **SERATO** or **ENGINE DJ** under **Lists for**. Each choice is independent. An existing Serato or Engine DJ library that SLKTR did not create disables that choice. Rekordbox XML leaves the PIONEER folder alone.
4. Open the counts under **CHECK** to see new and unchanged tracks, changed names, tracks changed on the drive, missing tracks and tracks that older players may skip. SLKTR does not convert the music. FAT32 cannot hold a file of 4 GB or more.
5. Choose **COPY TO** and the drive. **HIDE** leaves the copy running. After **CANCEL** or a disconnection, reconnect the same drive and choose **GO ON**.

SLKTR reads your originals and checks each copy. It skips unchanged tracks and leaves earlier copies on the drive when you drop a crate. Keep changes made by another program unless you want to replace them. Replacing a track loses edits on the drive. SLKTR saves copies of replaced lists on the computer. Wait for **COPY COMPLETE** before ejecting the drive through your operating system.

The Rekordbox file is saved as `SLKTR/rekordbox.xml` on the drive. In Rekordbox, import that file on your computer first; players do not read it. **Engine DJ is a test. No player has confirmed it yet. Try it before a gig.** The app leaves **ENGINE DJ** unchecked by default.

## Check your library

Open Settings, choose **Library** and click **RUN SCAN** under **LIBRARY HEALTH**. The scan shows when it last ran and counts **missing files**, **empty / unreadable** files, **duplicate groups**, **orphaned records** and **stale artwork entries**. The scan changes nothing.

Click a result to see the tracks behind it, with their folders and the reason. Results at zero do not open. **Drive is not connected** means that the whole drive is away, so connect it and scan again before you relink. The lists for **MISSING FILES** and **DUPLICATE FILES** also have a button that starts the fix: **SMART RELINK** and **MERGE DUPLICATES**.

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

A deck and the automatic tracklist use the title from your library when the music file has none.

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
3. **PLAYED.** How many tracks have played in this session. AutoDJ skips them. Click **CLEAR**, then **CLEAR** in the dialog, to let it play them again.
4. **Next.** The track that plays next, or the reason AutoDJ is waiting.

A track counts as played when it starts to play, not when it loads. The track that is playing now stays marked after **CLEAR**.

You can also clear the marks in Settings. Choose **Library**, click **CLEAR PLAYED** under **LIBRARY MAINTENANCE**, then **CLEAR** in the dialog.

The marks also end when you close SLKTR. Your [play history](#play-history) stays in both cases.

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

## Play history

SLKTR saves how often you played each track in your library, and when you last played it. A track counts once your audience has heard it for the time in **Add to tracklist after**, in Settings under **Recording**. You do not need to record. If you stop and continue the same track, or load it again right away, it still counts as one play.

The history stays when you close SLKTR, when you clear the **PLAYED** marks and when you find a moved file with **RELINK**. **MERGE DUPLICATES** adds the plays together and keeps the newest date. An import does not change it. Restoring a backup brings back the history of that backup, and **RESET LIBRARY** clears it.

The library does not show these numbers yet. SLKTR uses them in two places:

- [**MIRROR**](#what-mirror-removes) keeps the tracks that you played.
- Exports to **REKORDBOX XML** (also on a USB drive) and **TRAKTOR NML** include the number of plays. They do not include the date; **LEFT OUT** names what stays behind. The other formats leave out the play history too, and **LEFT OUT** names it.

## Start again with an empty library

Open Settings, choose **Library** and click **RESET LIBRARY**, then **RESET** in the dialog. This clears your library, including its folders, crates, cues, analysis, play history and queue. Your music files stay where they are.

SLKTR makes a backup folder inside `backups` in [the settings folder](settings-and-files.md#where-slktr-keeps-its-files) before it clears the library. If the backup fails, the reset stops. To get the library back, [restore the backup folder](settings-and-files.md#restore-a-backup).
