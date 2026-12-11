# Setting up Backblaze B2 (add-only ransomware protection)

Backblaze B2 supports **per-device add-only application keys** combined with
bucket lifecycle rules so a compromised computer can upload new backups and
hide obsolete versions, but **cannot permanently delete** your backup history.

## 1. Create a private bucket

1. Sign in to Backblaze B2 and create a **Private** bucket (for example,
   `household-backups`).
2. Keep **Default Encryption** enabled if desired (sietch already encrypts all
   repository data client-side with restic's format).

## 2. Configure a lifecycle rule for hidden versions

1. Open your bucket's **Lifecycle Settings → Custom Lifecycle Rules**.
2. Add a rule for your prefix (for example `sietch/`) with **Days till hide:
   (none)** and **Days till delete: 30** (or your preferred recovery window).
3. When sietch runs cleanup, it hides obsolete packs; B2 retains hidden
   versions for the lifecycle window so you can always recover from ransomware
   or accidental deletion.

## 3. Create an add-only Application Key (one per computer)

1. Open **Application Keys → Add a New Application Key**.
2. Name it for this computer (for example `sietch-laptop`).
3. Restrict access to **only** your backup bucket and prefix (`sietch/`).
4. Grant **Read and Write** (`listBuckets`, `listFiles`, `readFiles`,
   `writeFiles`) — **do NOT enable `deleteFiles`**.
5. Save the **applicationKey** in your password manager (for example
   `op://sietch/b2-laptop/app-key` or `keychain://b2-app-key`) and enter the
   **keyID**, **bucket**, and **prefix** in sietch.

During setup and `sietch dest check`, sietch verifies the key's permissions and
shows **Add-only (protected against ransomware)** when `deleteFiles` is absent.
