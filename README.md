# SnazzyShell

A retro desktop shell for Windows 10 and 11, written in Rust.

SnazzyShell hides the taskbar that Windows draws and puts its own in its place,
drawn in the style of a mid-90s desktop. It runs on top of Windows: no system
file is patched and nothing is injected into Explorer. Closing SnazzyShell puts
the native taskbar back.

This is an early prototype.

## Screenshots

<p align="center"><img src="docs/taskbar.png" alt="The SnazzyShell bar: Start button, quick launch, window buttons, notification area and clock"></p>

<p align="center">
  <img src="docs/start-menu.png" height="520" alt="The Start menu with Programs open">
  &nbsp;
  <img src="docs/pinball.png" height="352" alt="Pinball: the Orbit Station table">
</p>

<p align="center"><img src="docs/games.png" width="640" alt="Mines, Snow Dash and Klondike side by side"></p>

## What works

- A bar docked to the bottom of the primary screen that reserves its own space,
  so maximised windows stop above it.
- One button per open window, with its icon and title. Click to bring a window
  forward; click the button of the window in front to minimise it. Right-click
  for Restore, Minimize, Maximize and Close.
- A Start menu drawn in the retro style: side banner, large icons, cascading
  submenus that wrap into columns. It holds Programs (from your Start Menu
  folders), Documents (recently opened), Settings, Find, Run, Exit and Shut
  Down. Works with the mouse and with the arrow keys, Enter and Esc.
- The notification area: the icons of running programs and of Windows itself
  (volume, safely remove hardware, Bluetooth and so on). Left, right and
  double clicks go to the program behind the icon. White icons made for a dark
  taskbar are shown in black so they stay visible.
- A network symbol that opens the network panel, shown until Windows hands
  over its own network icon.
- A clock in your regional time format. On Windows 11 a click opens the
  calendar and notifications.
- Show desktop: click the narrow button in the bottom-right corner.
- Drag the top edge of the bar to make it taller, one row of buttons at a
  time. The number of rows is remembered.
- A third style, Dock: a slim bar along the top of the screen (logo menu, the
  program in front, tray icons, date and time) and a dock of large icons at
  the bottom (the file manager and Quick Launch shortcuts, one icon per open
  window, and a show-desktop button). The icons grow under the pointer, and
  the logo (a pear) opens a short rounded menu. The tray is frosted glass
  where Windows offers it. With the title bars switched on, windows get a
  light bar with three round buttons at the left.
- Files, a small file browser for the Dock style: a sidebar of places, back,
  forward and up, and the folder as icons, as a list, or as columns with a
  preview of the chosen file. It opens folders and
  files and changes nothing on disk. Also `SnazzyShell.exe --files [folder]`.
- Two retro styles. Classic 95: a grey Start menu banner and a plain bar. Classic 98:
  a blue banner, a longer Start menu (Windows Update, Favorites, Help, Log
  Off) and a Quick Launch strip with the shortcuts from the Windows Quick
  Launch folder.
- Retro title bars on the windows of other programs (experimental, off by
  default, Windows 11). Every application window gets square corners and a
  grey border. A window with a standard title bar also gets a retro one
  painted over it, with its own minimise, maximise and close buttons, in the
  colours of the chosen style. Programs that draw their own title bar
  (browsers, most modern apps) only get the corners and the border.
- Four small games of SnazzyShell's own under Start > Programs > Games:
  Mines, Klondike, Snow Dash (ski ahead of an avalanche) and Pinball (the
  "Orbit Station" table: bumpers, lanes, targets, a hole, slingshots, a best
  score, sparks, and sound effects and music that are made from simple waves
  when the game starts; both can be switched off in its Game menu). Its
  pictures are in `assets/pinball`, cut from the artwork in
  `assets` by `tools/cut_pinball_art.py`, and are built into the program. Each
  runs in its own process: `SnazzyShell.exe --game mines|klondike|snowdash|pinball`.
- A settings window, under Start > Settings and in the right-click menu of
  the bar. It sets the style, the text on the Start menu banner, the number
  of rows, and the retro title bars.
  Settings are kept in `%APPDATA%\SnazzyShell\settings.ini`.
- Scales with the display's DPI setting.

## Not there yet

- Tooltips, and hiding tray icons you do not want to see.
- Retro-style right-click menus; for now they are standard popup menus.
- Underlined letters in the Start menu as keyboard shortcuts.
- Bars on secondary monitors; their native taskbars stay as they are.
- The Windows key still opens the native Start menu.
- More themes, and a dock.
- The 3D frame around application windows; only their title bar is restyled.

## Build and run

Needs the Rust toolchain (MSVC target).

```powershell
cargo run --release
```

To close it, right-click an empty part of the bar and choose **Exit
SnazzyShell**, or pick it from the Start menu, or run:

```powershell
SnazzyShell.exe --quit
```

## If the native taskbar stays hidden

SnazzyShell restores the native taskbar when it closes, when you log off, and
when it crashes. If its process was killed instead, run:

```powershell
SnazzyShell.exe --restore
```

## How it is built

| File | What it does |
|---|---|
| `src/main.rs` | Command line, single instance, crash safety |
| `src/bar.rs` | The bar window: layout, drawing, clicks, docking |
| `src/tasks.rs` | Which windows get a button, and their icons |
| `src/tray.rs` | The notification area: collecting icons and passing clicks on |
| `src/start_menu.rs` | The Start menu |
| `src/settings.rs` | The settings, their file and their window |
| `src/dock.rs` | The dock of the Dock style |
| `src/files.rs` | The file browser |
| `tools/make_app_icon.py` | Makes `assets/snazzyshell.ico`, the exe's icon, from `assets/snazzyshell-icon.png` |
| `build.rs` | Puts the icon and version details into the exe |
| `tools/make_files_icon.py` | Makes the file browser's icons from `assets/Finder-Icon.png` |
| `src/frames.rs` | Retro title bars on other programs' windows |
| `src/games/` | The games and the window they share |
| `src/native_bar.rs` | Hiding and restoring the native taskbar |
| `src/theme.rs` | Colours and bevelled edges |

All artwork is SnazzyShell's own. It does not use icons, logos or sounds from
any other operating system.
