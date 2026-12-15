# Privacy Policy

Android Desktop has no telemetry, accounts, or cloud service. Data stays on your
computer except for the ADB/scrcpy connection to your phone.

The full policy — what is stored locally (`layout.json`, settings, logs), what
is never collected, screenshot/recording behavior, and deletion steps — is in
[docs/PRIVACY.md](docs/PRIVACY.md).

Summary:

- No analytics or automatic crash upload.
- Desktop layout and logs stay local; logs are not uploaded.
- Screenshots/recordings are written only when you pass an explicit flag.
- Clipboard, audio, and file transfer are not enabled in current builds.
- Uninstalling removes the host app; revoke USB debugging on the phone
  separately.
