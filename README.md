<div align="center">

<img src="src/logo.svg" width="112" alt="Recovery logo">

# Recovery

**Get deleted photos and videos back from a Windows drive.**

![Windows](https://img.shields.io/badge/Windows-1a161b?style=flat-square)
![Rust](https://img.shields.io/badge/engine-Rust-f5a9c8?style=flat-square&labelColor=1a161b)
![TypeScript](https://img.shields.io/badge/interface-TypeScript-f5a9c8?style=flat-square&labelColor=1a161b)
![Tauri 2](https://img.shields.io/badge/app-Tauri_2-f5a9c8?style=flat-square&labelColor=1a161b)

[Tour](#tour) · [Use](#use) · [More tools](#more-tools) · [Evidence](#evidence) · [How it works](#how-it-works) · [Limits](#limits) · [Development](#development)

<img src="docs/scan.png" width="900" alt="A deep scan in progress: files found by type, extension and condition, and the map of the disk">

</div>

- **Read-only.** The scanned drive is never opened for writing, and no file can be saved to it.
- **Honest.** Each file is marked good, damaged or lost, with the reason.
- **Thorough.** It reads the file index of NTFS, exFAT and FAT32, then searches free space, even on a formatted drive.
- **Provable.** Each recovery comes with a SHA-256 report and a signed record.

## Tour

One question at a time, from the drive to the recovered files.

<table>
  <tr>
    <td width="50%"><img src="docs/source.png" alt="Choosing the drive"><br><b>1. Source</b><br>A drive, an earlier date of a drive, a disk image or a saved scan.</td>
    <td width="50%"><img src="docs/method.png" alt="Choosing how to search"><br><b>2. Method</b><br>Quick Scan, Deep Scan or a copy of the drive first; the date for a Windows snapshot.</td>
  </tr>
  <tr>
    <td><img src="docs/scan.png" alt="Following the scan"><br><b>3. Scan</b><br>Live figures by type, extension and condition, and a map of the disk blocks. Never file contents.</td>
    <td><img src="docs/files.png" alt="Choosing the files"><br><b>4. Files</b><br>What the scan found: sort, filter, inspect, choose.</td>
  </tr>
  <tr>
    <td><img src="docs/destination.png" alt="Choosing the destination folder"><br><b>5. Destination</b><br>The folder to save to, never on the scanned drive.</td>
    <td><img src="docs/result.png" alt="The recovered files"><br><b>6. Result</b><br>The recovered copies, with SHA-256, origin and report.</td>
  </tr>
</table>

<sub>The pictures show the real interface with made-up drives and files.</sub>

## Use

> [!IMPORTANT]
> Stop using the drive that held the files: anything written to it can erase them for good. Keep `recovery.exe` on another drive too.

1. Run `recovery.exe`. It needs no installation. Windows asks for administrator rights, which reading a raw drive requires.
2. Pick the drive, then the method:

   |          | Quick Scan                                  | Deep Scan                              |
   | -------- | ------------------------------------------- | -------------------------------------- |
   | Finds    | The deleted files the drive still remembers | The same, plus those in all free space |
   | Takes    | Minutes at most                             | The time to read the disk              |
   | Best for | Recent deletions                            | A formatted card, or a last resort     |

3. Choose the files and save them to another drive.

A drive without a readable filesystem always gets a full search. The steps at the top of the window lead back to any earlier answer.

| Shortcut                       | Action                      |
| ------------------------------ | --------------------------- |
| <kbd>↑</kbd> / <kbd>↓</kbd>    | Previous / next file        |
| <kbd>Space</kbd>               | Select or deselect the file |
| <kbd>Shift</kbd> + click       | Select a range              |
| <kbd>Ctrl</kbd> + <kbd>A</kbd> | Select all files shown      |
| <kbd>Ctrl</kbd> + <kbd>F</kbd> | Search                      |

## More tools

| Tool                        | What it does                                                                                                                                                                                  |
| --------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Diagnosis**               | Samples the free space of the chosen drive and says whether a deep scan is worth it. An estimate, not a promise.                                                                              |
| **Copy the Drive First**    | Copies a drive to a file, with a log of its unreadable places, then scans the copy. Best for a failing drive. If the drive stops responding, the incomplete image is kept and marked as such. |
| **Save Scan… / Resume**     | A stopped deep scan goes on from where it was. A saved scan is refused when the drive is another one or was formatted.                                                                        |
| **Verify**                  | Reads whole files. JPEG (except progressive) and PNG are fully checked; MP4 and MOV have the place of every frame checked, not the picture itself. Other formats have no full check.          |
| **Missing numbers**         | Lists gaps in camera numbering, such as `IMG_0412 to IMG_0431`. A lead, not proof.                                                                                                            |
| **Earlier Date of a Drive** | Lists photos and videos present in a Windows shadow copy and gone or changed today. It compares names, sizes and dates, not contents.                                                         |
| **Repair Video…**           | Rebuilds an MP4 or MOV whose recording was cut, with a healthy video of the same camera. H.264 and HEVC, picture only, no sound.                                                              |
| **Previews**                | Recovers a damaged photo with the smaller picture stored inside it, when that one is sound.                                                                                                   |
| **Thumbnail caches**        | **Disk Image** also reads the thumbnail caches of Windows (`thumbcache_*.db`).                                                                                                                |

> [!NOTE]
> The latest deep scan is also saved every minute, unless `%LOCALAPPDATA%` is on the scanned drive (usually the Windows drive): then use **Save Scan…**. The saved list holds file names, dates and places in clear; **Forget Last Scan** deletes it.

Date, camera and place come from the file itself and can be wrong or edited.

## Evidence

Each recovery saves three files next to the copies:

| File                         | Content                                                                                                      |
| ---------------------------- | ------------------------------------------------------------------------------------------------------------ |
| `recovery-report.csv`        | Path, SHA-256, size, dates, condition, original folder, first sector, fragments, source and unreadable bytes |
| `recovery-evidence.json`     | The same facts, for **Check Evidence…**                                                                      |
| `recovery-evidence.json.sig` | Its Ed25519 signature                                                                                        |

**Check Evidence…** tells whether the record or a file changed since. The signature proves integrity, not who recovered the files or when: the key belongs to this computer, and is stored in `%LOCALAPPDATA%` with the latest scan.

The digest covers the recovered copy, where sectors the disk could not read are zeros. Previews and rebuilt videos are marked as such in the report: they are not the original files.

> [!WARNING]
> Windows itself writes to a mounted drive. For evidence, use a hardware write blocker or make a raw image first, then choose **Disk Image**.

## How it works

```mermaid
flowchart LR
    A[Drive or image] --> B[Read file index]
    B --> C[Check contents]
    C -->|Deep Scan| D[Search free space]
    C -->|Quick Scan| E[Files to choose]
    D --> E
```

1. **Read file index** (NTFS, exFAT, FAT32): finds deleted files with their name, folder and date, even after the Recycle Bin was emptied (NTFS).
2. **Check contents**: checks that the content is still there, that no existing file uses its place, and that it looks like the format of the name. Two deleted files that claim the same place are both marked Doubtful: the content may be the other one’s.
3. **Search free space**: finds files by signature, without their name. Also works on a formatted or unreadable drive.

| Formats found by signature |                                                                                |
| -------------------------- | ------------------------------------------------------------------------------ |
| Photos                     | JPEG, PNG, GIF, WebP, BMP, TIFF, HEIC, AVIF, DNG, CR2, CR3, NEF, ARW, ORF, PEF |
| Videos                     | MP4, MOV, M4V, 3GP, MKV, WebM, AVI, WMV, TS, MTS                               |

RAF, PSD, FLV, MPG and VOB files are found only while the file index still names them.

## Limits

- **SSDs**: TRIM usually erases the content soon after deletion. No software can bring it back.
- **Fragmented files** are fully recoverable only while the file index still describes them.
- **Compressed NTFS files** are recovered through the file index, not by the search of free space.
- **Encrypted NTFS files** are skipped.

## Development

```sh
npm install
npm run tauri dev      # no administrator rights: disk images only
npm run tauri build    # target/release/recovery.exe
```

Checks:

```sh
npm run check
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo nextest run
```

| Folder        | Content                                      |
| ------------- | -------------------------------------------- |
| `crates/core` | Filesystems, formats, scan and recovery      |
| `src-tauri`   | Windows drives, sessions, evidence, commands |
| `src`         | Interface                                    |
