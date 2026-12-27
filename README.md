# JabJor

A small screen capture tool for Windows: pictures, long scrolling pages and video with sound and camera, with an editor for arrows, boxes, text, steps, highlights and blur that also cuts video. Written in Rust, three small programs, no account, no watermark, no time limit, nothing sent anywhere.

![The JabJor editor: a captured shop page with a step number, a box, a highlight, a callout and a blurred phone number](docs/editor.png)

## What it does

### Capture an area, a window or a screen

Press PrintScreen and drag, or click a window. The size, the exact pixel and its colour are shown while you choose.

![Choosing an area of a web page, with the rest of the screen dimmed](docs/capture.jpg)

### Capture a whole web page

Click the page and it scrolls by itself. You get one picture from top to bottom.

| Click the page | Get all of it |
|---|---|
| ![Long page mode with the web page chosen](docs/long-choose.jpg) | ![The finished long picture open in the editor](docs/long-page.jpg) |

### Record video with sound and camera

Choose the microphone, computer sound and camera before you start. A line under each slider shows that sound is coming in.

![The panel before a recording, over the web page to be recorded](docs/record.jpg)

### Cut the video

Drag on the film strip to choose a part, then cut it out or keep only that part. Save as MP4 or GIF.

![A recording in the editor with a part of the film strip chosen](docs/video.jpg)

### Choose your own keys

Click a key, press the new one, and it is saved.

<img src="docs/keys.png" width="420" alt="The keyboard shortcuts window">

### Light or dark, English or Thai

![The same editor in the light theme with Thai menus](docs/editor-thai.png)

The shop in these pictures is made up, and its photos were made with AI. The device names in the recording panel are examples.

The menus are in English. Thai is built in: choose **Language** in the tray menu, or press **EN** at the bottom of the editor.

## Install

[**Download jabjor-setup.exe**](https://github.com/platprompt/jabjor/releases/latest/download/jabjor-setup.exe) and open it. Windows 10 version 2004 or later, 64-bit. It installs for you only and needs no administrator rights.

Tested on one Windows 11 PC so far. Windows 10 and recordings of an hour or more have not been tested yet.

The file has no paid code-signing certificate, so Windows may show *Windows protected your PC* the first time. Choose **More info**, then **Run anyway**. Each release lists the SHA-256 of its files if you want to check yours first.

- **Update:** open the newer setup. It closes JabJor, saves a recording in progress and starts JabJor again. Your settings stay.
- **Remove:** Windows Settings, Apps, Installed apps, JabJor. Pictures and videos are never deleted.
- **Without installing:** the portable `.zip` on the [releases page](https://github.com/platprompt/jabjor/releases) holds the same programs. Unpack it anywhere and run `jabjor.exe`.
- **Without questions:** `jabjor-setup.exe /quiet`, with `/dir=<folder>`, `/startup=0` or `/desktop=1` if wanted.

## Use

JabJor waits beside the clock. Click its icon to capture, right-click it for the menu.

**To open the editor**, search Windows for **JabJor Editor**, or right-click the icon and choose **Open editor**. Opening JabJor again from the Start menu while it runs shows the editor too. Your earlier pictures and videos are on its right side.

| Key | What it does |
|---|---|
| PrintScreen | Drag an area or click a window. Enter takes the whole screen, L switches to a long page, V to video, C copies the colour under the mouse, Esc cancels |
| Ctrl+Shift+PrintScreen | Long page: click a web page and it scrolls down and joins everything into one picture |
| Ctrl+PrintScreen | The screen the mouse is on |
| Alt+PrintScreen | The window in use |
| Shift+PrintScreen | Record video: choose the area, then what to record. Press again to stop |
| Ctrl+Alt+S | Spare key that also works over administrator windows |

These are the keys it starts with. To change one, right-click the icon, choose **Keyboard shortcuts**, click the key and press the new one: it is saved and works at once. A key that types something needs Ctrl, Alt or Win with it. If another capture program uses the same key, JabJor gets it first while it runs. Over administrator windows the other program may still get it, so turn the key off there too if that matters.

A long page starts from what is on screen and goes down, so scroll to the top first to get all of it. While it runs, Enter stops there and keeps the picture, Esc throws it away. Bars that stay in place, such as a page header or chat button, appear once. The longest picture is 30,000 pixels.

### Recording

Before a recording starts, a panel asks what to record: microphone, computer sound and camera, each with its own switch, device and, for sound, loudness from 0 to 200 %. A line under each slider moves with the sound, so you see that the microphone works before you begin. There is a choice of 30 or 60 frames per second, a countdown, the mouse pointer, and a ring that shows clicks. Enter starts. Your choices are remembered; to skip the panel, turn off **Ask before each recording** in the tray menu.

While recording, the small bar pauses, stops or discards, and turns the microphone, computer sound and camera on and off. The camera picture can be dragged anywhere inside the area and made larger or smaller with the mouse wheel. The bar itself is not in the video. If the microphone gives no sound at all, the bar says so.

A recording that is cut off, by a crash or a power failure, is saved up to that point the next time JabJor runs. Recording stops by itself before the drive is full, and the PC does not go to sleep meanwhile.

### Cutting a video

Videos open in the editor. Drag on the film strip under the video to choose a part, then **Cut out** or **Keep only this**. Cuts can be undone, and brought back later: they are a list beside the file, and the original video is never changed. **Save** writes a new MP4, or a GIF without sound. **Copy** gives the cut video to paste into a chat or folder. **Save frame** puts the picture you see into the library in full size.

| Key | What it does |
|---|---|
| Space | Play or pause |
| Left, Right | One frame back or forward, with Shift one second |
| I, O | Start and end of the choice here |
| Delete | Cut out the choice |
| F | Save this frame as a picture |

### Colours

Press C while choosing an area to copy the colour under the mouse, such as `#1E88E5`. In the editor, press I and click the picture: the colour is copied and the pen in use takes it.

### Your files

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
| `crates/media` | Reading, cutting and repairing video, GIF |
| `crates/capture` | `jabjor.exe`: tray icon, keys, choosing an area, long pages |
| `crates/editor` | `jabjor-editor.exe`: runs only while its window is open |
| `crates/recorder` | `jabjor-recorder.exe`: H.264 and AAC in MP4 |
| `crates/setup` | `jabjor-setup.exe`, and the uninstaller it leaves behind |

They are separate processes, so one failing does not take the others with it.

`scripts/test_*.py` drive the real programs on your own screen, so leave the mouse alone while they run and quit JabJor first. `test_panel.py` uses your microphone and camera for a few seconds and deletes the result. They test what is in `dist`; set `JAB_BIN` to test another folder. `test_scroll.py` also needs Playwright and Pillow, and compares each long page with the browser's own full-page picture. `test_setup.py` installs, updates and removes JabJor for real, and stops if you already have it installed.

The interface uses LINE Seed Sans TH when it is installed, otherwise Leelawadee UI, which every Windows has.

## Not there yet

Text recognition, cutting out the middle of a picture, drawing on the screen while recording, a separate sound track for each source. Notifications from other programs are recorded if they appear in the area, so turn on Do not disturb in Windows first.
A sidebar that stays in place while the page scrolls repeats down a long picture.

## License

JabJor is free, at home and at work. You may copy it, change it and share it. You may not sell it, or sell something that is mostly JabJor. The full terms are in [LICENSE](LICENSE): MIT with the Commons Clause. That makes the source available, but not open source in the strict sense.

## ภาษาไทย

โปรแกรมแคปจอ แคปหน้าเว็บยาว แก้ภาพ และอัดวิดีโอสำหรับ Windows ใช้ฟรี

### ติดตั้ง

1. [ดาวน์โหลด jabjor-setup.exe](https://github.com/platprompt/jabjor/releases/latest/download/jabjor-setup.exe) แล้วเปิดไฟล์
2. ถ้า Windows ขึ้นหน้าต่างสีน้ำเงิน ให้กด **More info** แล้วกด **Run anyway** เพราะไฟล์ยังไม่มีใบรับรองแบบเสียเงิน
3. กด **Install** เสร็จแล้วกด PrintScreen เพื่อแคปได้เลย

**เปลี่ยนเมนูเป็นไทย** คลิกขวาที่ไอคอนข้างนาฬิกา เลือก **Language** แล้วเลือก **ไทย**

ตอนนี้ทดสอบบน Windows 11 เครื่องเดียว ยังไม่ได้ทดสอบบน Windows 10 และการอัดยาวเป็นชั่วโมง

### วิธีใช้

- **เปิด Editor** ค้นใน Windows ว่า **JabJor Editor** หรือคลิกขวาที่ไอคอนข้างนาฬิกาแล้วเลือก **Open editor** ถ้าเปิด JabJor ซ้ำจากเมนู Start ตอนที่ทำงานอยู่แล้วก็เข้า Editor เหมือนกัน ภาพและวิดีโอเก่าอยู่แถบขวา
- **แคปหน้าเว็บยาว** กด Ctrl+Shift+PrintScreen แล้วคลิกที่หน้าเว็บ โปรแกรมจะเลื่อนลงและต่อเป็นภาพเดียวให้
- **อัดวิดีโอ** กด Shift+PrintScreen เลือกพื้นที่ แล้วเลือกไมค์ เสียงคอม และกล้อง แต่ละอย่างปิดเปิดได้ทั้งก่อนอัดและระหว่างอัด กดปุ่มเดิมอีกครั้งเพื่อหยุด
- **ตัดวิดีโอ** เปิดวิดีโอใน Editor ลากบนแถบด้านล่างเพื่อเลือกช่วง แล้วกดตัดทิ้งหรือเก็บเฉพาะช่วงนี้ บันทึกเป็น MP4 หรือ GIF ได้ ไฟล์ต้นฉบับยังอยู่ครบ
- **ตั้งปุ่มลัด** คลิกขวาที่ไอคอนข้างนาฬิกา เลือก **Keyboard shortcuts** คลิกปุ่มที่จะเปลี่ยน แล้วกดปุ่มใหม่บนแป้นพิมพ์ บันทึกให้ทันที
- **ดูดสี** กด C ตอนแคป หรือกด I ใน Editor แล้วคลิกที่ภาพ

**ส่งภาพที่เบลอให้คนอื่น** ให้ใช้ปุ่มคัดลอกหรือบันทึก อย่าส่งไฟล์ต้นฉบับจากคลังภาพ เพราะยังเห็นส่วนที่เบลอไว้

### เงื่อนไขการใช้

ใช้ฟรีทั้งส่วนตัวและในที่ทำงาน คัดลอก แก้ และแจกต่อได้ แต่ห้ามนำไปขาย เงื่อนไขเต็มอยู่ใน [LICENSE](LICENSE)
