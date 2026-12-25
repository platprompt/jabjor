# jabjor

A small screen capture tool for Windows: pictures, long scrolling pages and video, with an editor for arrows, boxes, text, steps, highlights and blur. Written in Rust, three programs of about 1 MB each, no account, nothing sent anywhere.

![The jabjor editor](docs/editor.png)

The menus are in English. Thai is built in: choose **Language** in the tray menu, or press **EN** at the bottom of the editor.

## Install

[**Download jabjor-setup.exe**](https://github.com/platprompt/jabjor/releases/latest/download/jabjor-setup.exe) and open it. Windows 10 version 2004 or later, 64-bit. It installs for you only and needs no administrator rights.

The file has no paid code-signing certificate, so Windows may show *Windows protected your PC* the first time. Choose **More info**, then **Run anyway**. Each release lists the SHA-256 of its files if you want to check yours first.

- **Update:** open the newer setup. It closes jabjor, saves a recording in progress and starts jabjor again. Your settings stay.
- **Remove:** Windows Settings, Apps, Installed apps, jabjor. Pictures and videos are never deleted.
- **Without installing:** the portable `.zip` on the [releases page](https://github.com/platprompt/jabjor/releases) holds the same programs. Unpack it anywhere and run `jabjor.exe`.
- **Without questions:** `jabjor-setup.exe /quiet`, with `/dir=<folder>`, `/startup=0` or `/desktop=1` if wanted.

## Use

jabjor waits beside the clock; right-click its icon for the menu.

| Key | What it does |
|---|---|
| PrintScreen | Drag an area or click a window. Enter takes the whole screen, L switches to a long page, V to video, Esc cancels |
| Ctrl+Shift+PrintScreen | Long page: click a web page and it scrolls down and joins everything into one picture |
| Ctrl+PrintScreen | The screen the mouse is on |
| Alt+PrintScreen | The window in use |
| Shift+PrintScreen | Record video. Press again to stop |
| Ctrl+Alt+S | Spare key that also works over administrator windows |

A long page starts from what is on screen and goes down, so scroll to the top first to get all of it. While it runs, Enter stops there and keeps the picture, Esc throws it away. Bars that stay in place, such as a page header or chat button, appear once. The longest picture is 30,000 pixels.

Pictures and videos are kept in `Pictures\jabjor\year-month`. What you draw is saved in a `.json` file beside the picture and the original is never changed. **The original file still shows whatever you blurred**, so share with *Copy* or *Save*, not by sending the original.

## Build

Needs Rust and Windows 10 version 2004 or later.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\package.ps1   # programs in dist, downloads in dist\release
cargo test --workspace
```

| Part | What it holds |
|---|---|
| `crates/core` | Pictures, drawings and undo, library, settings, language, clipboard |
| `crates/capture` | `jabjor.exe`: tray icon, keys, choosing an area, long pages |
| `crates/editor` | `jabjor-editor.exe`: runs only while its window is open |
| `crates/recorder` | `jabjor-recorder.exe`: H.264 and AAC in MP4 |
| `crates/setup` | `jabjor-setup.exe`, and the uninstaller it leaves behind |

They are separate processes, so one failing does not take the others with it.

`scripts/test_*.py` drive the real programs on your own screen, so leave the mouse alone while they run and quit jabjor first. They test what is in `dist`; set `JAB_BIN` to test another folder. `test_scroll.py` also needs Playwright and Pillow, and compares each long page with the browser's own full-page picture. `test_setup.py` installs, updates and removes jabjor for real, and stops if you already have it installed.

The interface uses LINE Seed Sans TH when it is installed, otherwise Leelawadee UI, which every Windows has.

## Not there yet

Text recognition, cutting out the middle of a picture, trimming video, GIF, webcam. A recording that is cut off by a power failure cannot be opened.
A sidebar that stays in place while the page scrolls repeats down a long picture.

## ภาษาไทย

โปรแกรมแคปจอ แคปหน้าเว็บยาว แก้ภาพ และอัดวิดีโอสำหรับ Windows
[ดาวน์โหลด jabjor-setup.exe](https://github.com/platprompt/jabjor/releases/latest/download/jabjor-setup.exe) เปิดแล้วกด Install เสร็จแล้วกด PrintScreen ได้เลย
ถ้า Windows ขึ้นหน้าต่างสีน้ำเงิน ให้กด **More info** แล้วกด **Run anyway** เพราะไฟล์ยังไม่มีใบรับรองแบบเสียเงิน
เปลี่ยนเมนูเป็นไทยได้ที่ไอคอนข้างนาฬิกา คลิกขวา เลือก **Language** แล้วเลือก **ไทย**
ไฟล์ต้นฉบับในคลังภาพยังเห็นส่วนที่เบลอไว้ เวลาส่งให้คนอื่นให้ใช้ปุ่มคัดลอกหรือบันทึก
