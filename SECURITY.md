# Security Policy

Please do not report security vulnerabilities in public issues.

Use the repository's private security advisory channel (GitHub Security
Advisories) or contact the maintainers privately. Include the affected
version/commit, host OS, Android model/version, reproduction steps, and impact.
Never include device serials, ADB keys, or personal screen content.

The full threat model, implemented controls, current gaps, and the release
security gate are in [docs/SECURITY.md](docs/SECURITY.md).

Important current limitations:

- ADB is root-equivalent; only use a trusted computer and cable.
- The scrcpy server jar hash is not enforced yet (release blocker).
- Wireless ADB exposes a privileged debugging channel on the LAN; prefer USB.
- No GPL code is linked; see
  [docs/THIRD_PARTY_NOTICES.md](docs/THIRD_PARTY_NOTICES.md).
