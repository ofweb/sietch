# Setting up 1Password for sietch

Keep backup passwords and cloud credentials in a dedicated 1Password vault so
sietch never writes secrets to disk and can be revoked at any time.

## 1. Install the 1Password CLI (`op`)

Make sure `op` is installed and on the daemon's `PATH` (typically `/usr/bin/op`
or `/usr/local/bin/op`). Check with:

```bash
op --version
```

## 2. Create a dedicated `sietch` vault

In 1Password, create a separate vault named **`sietch`** (do not grant your
personal or main vault to the backup daemon). Store only the items sietch needs
there, such as repository passwords and your Google Drive OAuth client secret.

## 3. Choose how the daemon gets access

For an interactive session, open **Secrets → Add 1Password** and leave the
token blank. Save the connection and use **Test connection**. The daemon
uses its own `op` environment. Approve access in the desktop app if prompted.
An unlocked CLI in a terminal does not guarantee that the daemon has access.
A successful test only confirms access at that moment.

On a new computer, paste the private invite in **Join** and choose
**Review invite**. Check the names of
the inviter and target computer before joining. Sietch checks the referenced
items and offers 1Password setup if needed. Recheck after unlocking or
restoring permissions. Pairing approval and any separate cloud sign-in
still happen independently. Never store the private invite in a shared
setup entry.

For scheduled backups that must run while the vault is locked, use a
dedicated service account and test access after restarting the daemon.

### Create a read-only Service Account token

1. In 1Password on the web, open **Integrations → Service Accounts** (or
   **Developer → Service Accounts**).
2. Create a service account (for example, **`sietch-laptop`**).
3. Grant access **only** to your **`sietch`** vault with **Read Items**
   permission (keep it read-only unless you explicitly want sietch to save newly
   generated secrets into the vault).
4. Copy the generated `ops_...` token once and paste it into sietch.

Sietch seals the token into this computer's native credential store
(`systemd-creds --user`) and writes only its `keychain://` reference to
`sietch.toml`. The plaintext token is never written to config or shown again.

## 4. Reference secrets in sietch

Use standard 1Password secret references:

```text
op://sietch/<item>/<field>
```

For example: `op://sietch/google-drive/client-secret`. Click **Test connection**
to verify which vaults the token can see, and **Test reference** to confirm the
daemon can resolve an item before using it.
