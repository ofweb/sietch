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

## 3. Create a read-only Service Account token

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
