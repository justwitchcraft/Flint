# Notes on several devices

Flint can keep a folder the same on several computers and phones. One of them is the server, and the others compare their folder with it. There is no account and no service in between: notes go from your device to your server, encrypted on the way.

## Set it up

**On the computer that will be the server:** open the folder in Flint, press Ctrl+, and choose *Sync*. Turn on *Let this computer be the server*. An address and a key appear.

**On every other device:** open a folder, or make an empty one for the notes. Press Ctrl+, and choose *Sync*, then type in the address and the key. If both folders have files, Flint asks before it joins them.

**On an Android phone:** install [the app](../README.md#on-android), tap *Connect to my server*, and type in the address and the key.

From then on, changes travel while Flint is open, also into notes you are looking at. A small cloud at the foot of the left panel shows how it goes.

On a phone, Flint also sends what you wrote when you leave it, and looks for changes about once an hour. Android decides when exactly.

This server works as long as Flint is open there with this folder. The next part is about one that is always there.

## A server without a window

Any computer with Linux that stays on will do, such as an old laptop. It needs no screen. Install Flint there and run:

```sh
flint serve ~/notes
```

It shows its address and its key. Ctrl+C ends it.

Building Flint takes a while on a small computer. If it runs the same system as your desktop, on the same kind of processor, copy the file `~/.local/bin/flint` from there instead.

To start it along with the computer, save this as `~/.config/systemd/user/flint.service`:

```ini
[Unit]
Description=Notes server of Flint

[Service]
ExecStart=%h/.local/bin/flint serve %h/notes
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
```

Then turn it on:

```sh
systemctl --user enable --now flint
loginctl enable-linger         # keeps it running when nobody is logged in
journalctl --user -u flint     # its address, the file with its key, and who connects
```

## Commands

| Command | What it does |
|:--|:--|
| `flint serve FOLDER` | Offers a folder. `--port 7000` uses another port, and `--new-key` locks out every device that has the old key |
| `flint connect SERVER FOLDER` | Asks for the key, connects a folder to a server and gets what is there |
| `flint sync` | Sends and receives once, for example from a script |
| `flint disconnect` | Forgets the server. All files stay in both places |

What `flint add`, `flint task` and `flint capture` write goes to the server on its own.

## What is kept the same

Everything in the folder: notes, pictures, PDF files and all others, also when they are renamed, moved or deleted.

These stay on their device:

- Hidden files and folders, whose names begin with a dot. So every device has its own `.obsidian` and `.trash`, and a `.git` is never touched.
- Empty folders, and links to files somewhere else.
- The settings of Flint and the older versions of notes, which are outside of the folder.

If a file has to be left alone, the Sync page of the settings names it and says why.

Other programs may change the folders at any time, on the server as well as on a device. But use only one way to sync a folder: two at once can make copies of notes that nobody needs.

## When two devices change the same note

| What happened | What you get |
|:--|:--|
| They changed different lines or words | One note with both changes |
| They changed the same words | Two notes. The one that was changed last keeps its name, and the other is "Note (other version)" |
| Both changed the same picture or other file | Two files, in the same way |
| One changed a note that the other deleted | The changed note |
| One changed a note that the other renamed | The changed note under its new name |

What is replaced or deleted is kept: older versions of a note are in its menu, and deleted files are in the trash.

If many files are gone at once, Flint asks before it removes them anywhere else. If the folder of a server is suddenly empty, nothing is removed at all, because maybe only a drive is missing.

Sync is not a backup, because mistakes travel as well. Keep a copy of your notes somewhere else.

## When the server has another address

Many routers give a computer a new address after a while. If Flint cannot find the server any more, the Sync page of the settings offers *Change address or key*. In the terminal, run `flint connect` again with the new address, and press Enter when it asks for the key.

The server shows its address on its Sync page, or when `flint serve` starts. Most routers can also be told to always give a computer the same one.

## Firewalls, and devices away from home

If the server cannot be reached, its firewall may be in the way. Open port 6683 (TCP) on that computer:

```sh
sudo ufw allow 6683/tcp

# or with firewalld
sudo firewall-cmd --permanent --add-port=6683/tcp
sudo firewall-cmd --reload
```

For devices in other networks, use a VPN such as WireGuard or Tailscale, and connect to the address that the server has there. Forwarding the port in your router works too, because nobody gets in without the key. But this part of Flint is new and nobody else has examined it yet, so a VPN is the safer choice.

## How it is protected

- Both sides prove that they know the key without sending it, and everything after that is encrypted. This is the [Noise protocol](https://noiseprotocol.org) (`Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s`) from the [snow](https://github.com/mcginty/snow) library. Neither snow nor Flint has had a formal audit.
- The key is made of 130 random bits. Whoever has it can read and change every note in the folder, so treat it like a password. A new key locks out all devices that have the old one.
- A server reads and writes nothing outside of its folder, and no hidden files in it.
- On the disks of your devices and of the server, notes are plain files. If somebody else could get hold of a disk, encrypt it.
