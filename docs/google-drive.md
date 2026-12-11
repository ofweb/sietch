# Backing up to Google Drive

sietch keeps its backups in one folder of your Google Drive, `sietch` unless
you name another. It can only see the files it created there: nothing else
in your Drive is listed, read or changed. How it works is in
[ADR-0012](../.workflow/decisions/adr/0012-google-drive.md).

You need three things: an OAuth client of your own (once), the destination
in sietch's config (once), and a sign-in on each computer.

## 1. An OAuth client of your own

sietch signs in to Google as an app. Each user creates their own Desktop app
in a Google Cloud project only they use, so there is no shared API quota or
central dependency. It costs nothing.

1. Open <https://console.cloud.google.com/> and create a project, for
   example `sietch`.
2. **APIs & Services → Library**: find **Google Drive API** and enable it.
3. **Google Auth Platform** (called "OAuth consent screen" in older
   consoles): set it up as **External**, with a name and your email. Under
   **Data Access**, add
   `.../auth/drive.file` only: "See, edit, create and delete only the
   specific Google Drive files you use with this app".
4. Under **Branding**, add what Google wants before it lets you publish.
   sietch's own pages do:
   - **Application home page**: `https://ofweb.github.io/sietch/`
   - **Application privacy policy link**:
     `https://ofweb.github.io/sietch/privacy.html`
   - **Authorised domains**: `ofweb.github.io`

   Save, then under **Audience**, **publish the app** (status "In
   production"). Until these are filled in, **Publish app** is greyed out,
   saying to complete the configuration on the Branding page. An app left in
   "Testing" gets sign-ins that stop working after seven days.
   `drive.file` isn't a sensitive scope, so Google doesn't review the app;
   its sign-in page says it's unverified, which is expected for your own.
5. **Clients → Create client** (or **Credentials → Create credentials →
   OAuth client ID**), of type **Desktop app**. Keep the client ID and the
   client secret.

Put the client secret in your password manager, for example as
`op://sietch/google-drive/client-secret` in 1Password. A desktop app's
client secret isn't really secret, but sietch handles it like one.

## 2. The destination

```sh
sietch dest add drive --plugin gdrive \
    --client-id 1234567890-abc.apps.googleusercontent.com \
    --client-secret op://sietch/google-drive/client-secret
```

This adds to `sietch.toml`:

```toml
[destination.drive]
plugin        = "gdrive"
client_id     = "1234567890-abc.apps.googleusercontent.com"
client_secret = "op://sietch/google-drive/client-secret"
# folder      = "sietch"   # the folder in My Drive
```

## 3. Sign in

```sh
sietch dest sign-in drive
```

This opens your browser at Google's sign-in, where you allow the app to see
the files it creates. Your browser then goes back to sietch on this
computer, which prints a token. `--no-browser` only prints the address, for
opening it yourself.

The token lets this computer reach the folder until you revoke it, at
<https://myaccount.google.com/permissions>. sietch doesn't store it. Keep it
in your password manager and point `token` at it:

```toml
[destination.drive]
# ...
token = "op://sietch/google-drive-laptop/token"
```

Then create this computer's repository there and back up:

```sh
sietch dest init drive
sietch run docs --wait
```

## Other computers

`sietch invite` passes the destination on, with its secret references. On
the new computer, after `sietch join`:

- if it reads the same password manager, the same `token` reference works;
- otherwise it signs in with `sietch dest sign-in drive`, and its own token
  goes in its own config.

Every computer must use the same OAuth client: Drive shows sietch's files
only to the client that created them.

## Good to know

- **The trash**: what cleanup removes goes to Drive's trash, and Drive
  empties it after 30 days. Until then you can get it back, and it still
  counts against your storage.
- **750 GB a day**: Google lets an account upload about that much a day. A
  first backup bigger than that stops with a message saying so, and carries
  on from where it was when the plan runs again.
- **Not against ransomware**: Drive has no add-only access. A computer that
  can back up can also move backups to the trash. The trash gives you 30
  days to notice.
- **Plain restic**: it can't reach Drive on its own. Use rclone
  (`restic -r rclone:<remote>:sietch/<device>`) with a remote that can see
  sietch's files, or download the folder first. `sietch dest password
  drive` prints the password.
