# EZVIZ Desktop Live Viewer

Desktop live viewer for EZVIZ built with PySide6 and embedded libmpv. Video is
served by `pyezvizapi stream proxy` over the VTM/VTDU cloud protocol, so no local
camera password or Open Platform key is required.

## Preview

![EZVIZ Live Desktop UI](assets/screenshot.png)

## Requirements

- Linux with X11 (WSLg works as long as `DISPLAY` is available)
- Python 3.10+
- `libmpv` for embedded video
- `ffmpeg` at `/usr/bin/ffmpeg`
- Python packages: declared in `pyproject.toml` (`PySide6`, `python-mpv`, `pyezvizapi`)
- Executable `bin/ffmpeg-fast` (low-latency wrapper for ffmpeg)

Example installation on Debian/Ubuntu/WSL (using `uv`):

```sh
# Install uv if needed: https://docs.astral.sh/uv/getting-started/installation/
sudo apt install libmpv-dev ffmpeg
uv sync --python 3.15
chmod +x ezviz bin/ffmpeg-fast
```

## Running

```sh
./ezviz
```

The `./ezviz` launcher automatically uses the interpreter from `.venv/bin/python`.

## First login

1. Enter your EZVIZ email and password.
2. If EZVIZ requests an MFA code, enter the code sent to your email/phone.
3. After a successful login, the token is stored in `ezviz_token.json` with mode
   `600`. This file is listed in `.gitignore`; never commit it or share its
   contents.
4. The list of cameras that support VTM is loaded automatically.

## Usage

- Select a camera in the left panel.
- Click **Start** or double-click the camera to start the live view.
- Click **Stop** to stop the stream.
- PTZ buttons send commands while pressed and stop when released.
- Choose a PTZ speed from 1–10 in the **Kecepatan PTZ** dropdown.
- **Login ulang** switches accounts/tokens and reloads the camera list.

Note: the camera must be online and the account must have a VTM resource. Offline
cameras are marked `— offline`, and Start will not open a stream.

## How it works

When Start is pressed, the app launches:

```sh
python -m pyezvizapi --token-file ezviz_token.json stream proxy \
  --serial <serial> --channel <channel> --listen-port 8558 \
  --ffmpeg-path bin/ffmpeg-fast --no-refresh-vtm
```

For encrypted cameras, `--decrypt-video` is added. Once port `127.0.0.1:8558` is
ready, libmpv plays `http://127.0.0.1:8558/<serial>.ts`. Proxy logs are written
to `proxy.log`.

## Troubleshooting

- **Proxy exits / times out**: check `proxy.log`. Make sure port `8558` is not
  already in use by another process.
- **No video**: make sure `libmpv` is installed and the session uses X11/XWayland
  (`DISPLAY` is available). On Wayland, the app selects the `xcb` backend when
  `DISPLAY` is set.
- **FFmpeg fails to launch**: make sure `/usr/bin/ffmpeg` exists and
  `bin/ffmpeg-fast` is executable.
- **Login fails / token expired**: click **Login ulang**; delete
  `ezviz_token.json` to log in from scratch.
- **No cameras listed**: make sure the account has a VTM resource and the camera
  is online.
