# Recovery

Finds deleted photos and videos on a Windows drive. Rust engine, TypeScript interface (Tauri).

## Use

Run `recovery.exe`, pick a drive, and start a scan. Windows asks for administrator rights, which reading a raw drive requires. The app opens the scanned drive read-only and refuses to save files to it. It needs no installation; keep it on another drive too.

- **Quick Scan** lists the deleted files the drive still remembers. Takes minutes at most.
- **Deep Scan** also searches all free space. Takes as long as the disk needs to be read.

A drive without a readable filesystem always gets a full search.

The window is an assistant, one question at a time. The steps at the top lead back to any earlier answer.

| Step        | Content                                                                                          |
| ----------- | ------------------------------------------------------------------------------------------------ |
| Source      | A drive, an earlier date of a drive, a disk image, a saved scan                                  |
| Method      | Quick Scan, Deep Scan or a copy of the drive first; the date for a Windows snapshot              |
| Scan        | Live figures by type, extension and condition, and a map of the disk blocks. Never file contents |
| Files       | What the scan found: sort, filter, inspect, choose                                               |
| Destination | The folder to save to, never on the scanned drive                                                |
| Result      | The recovered copies, with SHA-256, origin and report                                            |

| Shortcut    | Action                      |
| ----------- | --------------------------- |
| Up / Down   | Previous / next file        |
| Space       | Select or deselect the file |
| Shift+click | Select a range              |
| Ctrl+A      | Select all files shown      |
| Ctrl+F      | Search                      |

## More tools

- **Diagnosis**: choosing a drive samples its free space and says whether a deep scan is worth it. An estimate, not a promise.
- **Copy the Drive First**: copies a drive to a file, with a log of its unreadable places, then scans the copy. Best for a failing drive. When the drive stops responding, the incomplete image is kept and marked as such.
- **Save Scan… / Resume**: a stopped deep scan goes on from where it was. The latest deep scan is also saved every minute, unless `%LOCALAPPDATA%` is on the scanned drive (usually the Windows drive): then use **Save Scan…**. The saved list holds file names, dates and places in clear; **Forget Last Scan** deletes it. A saved scan is refused when the drive is another one or was formatted.
- **Verify**: reads whole files. JPEG (except progressive) and PNG are fully checked; MP4 and MOV have the place of every frame checked, not the picture itself. Other formats have no full check.
- **Missing numbers**: lists gaps in camera numbering, such as `IMG_0412 to IMG_0431`. A lead, not proof.
- **Earlier Date of a Drive**: lists photos and videos present in a Windows shadow copy and gone or changed today. It compares names, sizes and dates, not contents.
- **Repair Video…**: rebuilds an MP4 or MOV whose recording was cut, with a healthy video of the same camera. H.264 and HEVC, picture only, no sound.
- **Previews**: a damaged photo is recovered with the smaller picture stored inside it, when that one is sound. **Disk Image** also reads the thumbnail caches of Windows (`thumbcache_*.db`).

Date, camera and place come from the file itself and can be wrong or edited.

## Evidence

Each recovery saves `recovery-report.csv` next to the files: path, SHA-256, size, dates, condition, original folder, first sector, fragments, source and unreadable bytes. The digest covers the recovered copy, where sectors the disk could not read are zeros.

`recovery-evidence.json` holds the same facts and `recovery-evidence.json.sig` its Ed25519 signature. **Check Evidence…** tells whether the record or a file changed since. The signature proves integrity, not who recovered the files or when: the key belongs to this computer, and is stored in `%LOCALAPPDATA%` with the latest scan.

Previews and rebuilt videos are marked as such in the report: they are not the original files.

Windows itself writes to a mounted drive. For evidence, use a hardware write blocker or make a raw image first, then choose **Disk Image**.

## How it works

1. **Read file index** (NTFS, exFAT, FAT32): finds deleted files with their name, folder and date, even after the Recycle Bin was emptied (NTFS).
2. **Check contents**: checks that the content is still there, that no existing file uses its place, and that it looks like the format of the name. Two deleted files that claim the same place are both marked Doubtful: the content may be the other one’s.
3. **Search free space**: finds files by signature, without their name. Also works on a formatted or unreadable drive.

Formats recognised by signature: JPEG, PNG, GIF, WebP, BMP, TIFF, HEIC, AVIF, DNG, CR2, CR3, NEF, ARW, ORF, PEF; MP4, MOV, M4V, 3GP, MKV, WebM, AVI, WMV, TS, MTS.

## Limits

- SSDs: TRIM usually erases the content soon after deletion. No software can bring it back.
- A fragmented file is fully recoverable only while the file index still describes it.
- Compressed or encrypted NTFS files are skipped.

## Development

```
npm install
npm run tauri dev                    # no administrator rights: disk images only
npm run tauri build                  # target/release/recovery.exe
npm run check
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo nextest run
```
