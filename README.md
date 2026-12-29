# qBit Viewer
Windows dashboard for one or more qBittorrent WebUI clients. No torrent adding.

## Build on GitHub
    git init -b main
    git add .
    git commit -m init
    git remote add origin https://github.com/<you>/qbit-viewer.git
    git push -u origin main
Download the exe from Actions > latest run > Artifacts.
Release: `git tag v0.1.0 && git push origin v0.1.0`

## Build locally
    cargo build --release

Config (passwords in plain text): `%APPDATA%\qbit-viewer\config.json`
