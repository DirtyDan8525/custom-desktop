# Showing other apps' notifications in the notch

Checked January 2027. **Nothing is built yet**: every good route needs a decision first.

## Short answer

Windows has an official way to read notifications, `UserNotificationListener`. For an app like ours, a plain unsigned program, it only half works: it can read the list, but Windows refuses to tell it when something new arrives. To be told, the app needs a *package identity*, and that needs a signature the computer trusts.

## What we found

| Question | Answer | How sure |
|---|---|---|
| Does it work with no identity? | Asking for access and reading the list work. Subscribing to changes fails with `0x80070490`. So only checking over and over would work. | Reported to Microsoft in [WindowsAppSDK #6172][issue] and confirmed there by a second developer. [Seelen UI][seelen] falls back to checking for this reason. Not tried by us |
| What does Microsoft ask for? | The notification listener capability in a package manifest, plus the user's permission. The user can take that back in Settings. | [Microsoft][listener] |
| Can a small identity package next to our normal exe be unsigned? | Not in a usable way. Unsigned packages are for quick tests on Windows 11, and one with a program in it needs an administrator. Microsoft's identity package guide requires a trusted signature. | [Unsigned packages][unsigned], [identity packages][sparse] |
| Can it be self-signed? | Yes, after the certificate is added to Trusted People on that computer. | [Microsoft][sparse], and [PixelPerch][pixelperch], an open-source Rust app, does exactly this |
| Is an administrator needed? | Once, to add the certificate for the whole computer. Microsoft's guides disagree: one allows the current user's store, the other says App Installer only checks the computer's store. PixelPerch uses the computer's store. Plan for one prompt. | [Identity packages][sparse], [troubleshooting][trouble] |
| Is Developer Mode needed? | We found no requirement for it with a trusted signature. Installing signed apps from outside the Store is on by default since Windows 10 2004. | [Microsoft][signing] |
| What about updates? | PixelPerch replaces its exe without touching the package. The package is registered again only if the package itself changes or the app moves to another folder. A new certificate means a new administrator prompt. | PixelPerch's source. Not tried by us |
| Is there an official Phone Link interface? | None that lets a PC app read phone notifications. The public one is for approved Android apps that hand a task over to the PC. | [Microsoft][phonelink] |

Discord and Phone Link would both come through the same listener, but only for notifications they really send to Windows. Phone notifications should then arrive under Phone Link's name, not the phone app's. We have not tested either.

Windows would still show its own banner too. It can be turned off per app in Windows Settings.

## Recommendation, best first

1. **Publish in the Microsoft Store.** It is [free for individuals][store], and Microsoft signs the package, so there is no certificate to trust and no administrator prompt for it. Windows tells us about each notification, so no checking. The cost: an identity check with an ID and a selfie, a full package, Store review, and updates through the Store. An app that hides the taskbar might not pass review. We do not know.
2. **A self-signed identity package, off by default.** A "Show messages" switch explains it and asks for the administrator once. Also free and without checking. The downside is real: every friend's computer would trust our certificate, so whoever holds its private key could sign other packages that those computers accept. Microsoft describes self-signed certificates as for development and testing. If we do this: a certificate used for nothing else, the key never in this repository, and uninstalling removes the certificate. PixelPerch destroys the key after signing.
3. **No identity, and check every few seconds.** No certificate and no administrator, good for a quick try on one computer. But it keeps waking the computer, shows messages late, and relies on behaviour Microsoft does not promise.
4. **Paid signing.** Solves the trust problem, at [about $10 a month][signing] or more.

Not recommended:

- **Reading Windows' private notification database.** Its format is undocumented and can change with any update, it holds old and private messages from every app, and it skips the permission that protects them.
- **WNF**, the hidden event system mentioned as a workaround in the issue above. It is undocumented and can break with any update.
- **Turning off Defender or other protection, or adding our certificate as a trusted root.** Never needed for this.

The rules for showing messages are ready in `crates/core/src/notch.rs`, so any of these routes only has to call `Notch::message`.

[issue]: https://github.com/microsoft/windowsappsdk/issues/6172
[seelen]: https://github.com/eythaann/seelen-ui/blob/009ba721aa64d635126eb0165538f16d3e7f5eb7/src/background/system_modules/notifications/application/windows/mod.rs
[listener]: https://learn.microsoft.com/en-us/windows/apps/develop/notifications/app-notifications/notification-listener
[unsigned]: https://learn.microsoft.com/en-us/windows/msix/package/unsigned-package
[sparse]: https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/grant-identity-to-nonpackaged-apps
[trouble]: https://learn.microsoft.com/en-us/windows/msix/msix-troubleshooting-guide
[signing]: https://learn.microsoft.com/en-us/windows/msix/package/signing-package-overview
[pixelperch]: https://github.com/rover1218/pixelperch/blob/b5407edbb6a10d535ee1f5accb7b3f9725551793/src/setup/identity.rs
[phonelink]: https://learn.microsoft.com/en-us/windows/cross-device/phonelink
[store]: https://blogs.windows.com/windowsdeveloper/2025/09/10/free-developer-registration-for-individual-developers-on-microsoft-store/
