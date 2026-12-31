---
title: "Sync"
description: "Keep your profiles, tabs and settings the same on every computer, end-to-end encrypted, with no account."
date: "2026-12-01"
---

Keep your profiles, tabs, bookmarks and settings the same on every computer, without an account.

## How it works

Ardia has no sync server and no account. It writes encrypted files to a shared folder or, on desktop, directly to an S3-compatible bucket.

If you use a folder, the service that syncs it carries the files to your other devices.

- On the Mac, the folder is **iCloud Drive › Ardia Sync** by default.
- On Linux, you choose a folder that a service like Syncthing, Nextcloud or Dropbox keeps in sync.
- On Windows, you choose a folder, for example one in OneDrive.

You can also use Dropbox, a network drive or any other folder that syncs between your computers.

Everything is locked with a key that only your devices hold. Your 24-word **recovery phrase** is that key in words: anyone who joins needs it, and you'll need it to recover your data.

## Turn on sync on your first computer

:::steps
### Open Sync settings [!toc]

Go to **Settings › General › Sync**.

For S3 storage, such as Cloudflare R2, Backblaze B2 or MinIO, click **More › Use S3 Storage…**. Enter the endpoint, region, bucket and optional folder in the bucket. Enter your access key ID and secret access key, then click **Connect**.

### Turn it on [!toc]

Click **Turn On**.

If you're syncing through a folder, Ardia asks you to choose one on Linux and Windows. On the Mac, click **Open iCloud Settings** if iCloud Drive is off, or **Choose…** to pick another folder.

### Save your Recovery Kit [!toc]

Ardia shows **Save Your Recovery Kit**. Save it somewhere safe, away from this computer. It holds the recovery phrase you'll need if you ever lose access to this device.
:::

:::warning{notitle}
Keep your recovery phrase safe. If you lose it and no other device is still syncing, nobody can unlock your synced data, including us.
:::

## Add another computer

:::steps
### On the computer that already syncs [!toc]

Go to **Settings › General › Sync** and click **Connect Another Device…**. Click **Show Code** to show a code with your recovery phrase.

### Get the words to the new computer [!toc]

Scan the code with your phone's camera to copy the words, then enter them on the other computer. On a Mac, you can paste them with Universal Clipboard from your iPhone. You can also click **Show Words** and type them in.

### On the new computer [!toc]

Open **Settings › General › Sync** and choose the same storage as on the first computer.

- For a shared folder, choose the same sync folder.
- For S3, click **More › Use S3 Storage…** and use the same endpoint, region, bucket and folder. Enter your access keys on this computer too, then click **Connect**.

Click **Enter Recovery Phrase…** and enter the 24 words.
:::

Once connected, **Profiles on your other devices** lists profiles this computer doesn't have yet. Click **Add to This Mac** (or **Add All**) to bring them over.

## What syncs

Under **What syncs**, turn each kind of data on or off:

| Data | What it covers |
|---|---|
| **Bookmarks** | Each synced profile's bookmarks bar and other bookmarks. |
| **History** | The last 90 days. |
| **Open Tabs** | Your other devices' tabs, listed in the tab menu. |
| **Pinned Tabs and Groups** | Pinned tabs and pinned tab groups. |
| **Passwords** | Saved passwords. Turning sync off never removes them from this computer. |
| **Extensions** | Extensions from the Chrome Web Store, whether they're on, and whether they're pinned. |
| **Settings** | Search engine, appearance, tab and keyboard settings. |

Turn on **All open tabs, not just pinned ones** to keep the same open tabs on every computer.

You choose which profiles sync on each profile's page: **Settings › Profiles**, pick a profile, then **Sync this profile**.

### Tabs from your other devices

Click the chevron next to **New Tab** to open the tab menu. With **Open Tabs** syncing, it lists **Your [device] Tabs** for each of your other devices, so you can pick up where you left off.

## Manage sync

The **Devices** list shows every computer syncing with this one and when it last synced. Click **Remove…** to take one off the list.

Click **Advanced…** for:

- **Save Recovery Kit…** and **Copy Recovery Code**
- **Sync Now**
- **Show Sync Folder in Finder** (or your file manager) if you use a shared folder
- **Stop Syncing…**

When you stop syncing, everything on this computer stays as it is. Ardia also asks whether to **Keep Sync Data** in the folder, or **Delete My Sync Data**, which stops sync on all your other devices too. If you sync through a bucket that keeps old versions of files, the encrypted old versions stay there until you delete them or the bucket's lifecycle rules do.

## Privacy

- Your data is encrypted on your device before it's written to the folder or bucket. The storage service only ever holds sealed files it can't read.
- The key stays on your devices (in your Keychain on the Mac).
- Ardia sends nothing to us for sync. It only reads and writes files in the folder or bucket you picked.
- Your storage provider (Apple for iCloud Drive, for example) stores those sealed files under its own privacy policy.

## Sync with your phone

The iPhone and Android apps can sync through a shared folder. They can't connect directly to an S3 bucket. On Android, another app has to copy the sync folder to your phone and back. See [Ardia on your phone](./phone.md) for how to pair each one.

## If something goes wrong

:::accordion
::item[There’s no synced data in this folder yet]
The folder you picked is empty. Choose the folder your other devices sync to, or wait for it to finish downloading.

::item[The recovery phrase doesn’t match the synced data]
Check the phrase for typos, or make sure you chose the same folder your other devices use.

::item[iCloud Drive is off]
Click **Open iCloud Settings** and turn on iCloud Drive, or click **Choose…** to use a different folder.

::item[The sync folder is missing]
If the folder was deleted, click **Recreate Folder…** to make a new one and upload this computer's synced data. If the folder is on a disconnected drive, or still downloading from another device, reconnect it or wait instead.
:::
