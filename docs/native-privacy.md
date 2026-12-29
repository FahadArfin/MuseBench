# MuseBench native privacy and local data

MuseBench is an independent Windows desktop client. Local project and chat records, drafts, preferences and embedded browser storage use the native profile you select. Protect that directory like a browser profile. The app uses Windows Credential Manager for supported API credentials. Provider sign-in sessions can expire or be revoked.

## Network features

- Opening provider pages, signing in or sending a prompt communicates with the selected provider. Requests can include attachments and project context. Review permissions before enabling tools that access files, commands or network services.
- Dictation and voice send microphone audio for processing. Optional prompt completion shares draft text when enabled. Disable these features in Voice settings or leave them unused. Voice API billing is separate from Muse Code.
- Sites, connected apps and other integrations can receive information you choose to share. Their own retention and account policies apply. See [Meta privacy](https://www.facebook.com/privacy/policy/) and the policies for each service you connect.
- Checking for updates contacts GitHub. Windows App Installer can check for updates on launch on managed installations. These checks expose connection information such as your IP address. See [GitHub privacy](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement) and [Microsoft privacy](https://privacy.microsoft.com/privacystatement).

## Updates and removal

The Windows package contains app files. Managed installs remember your chosen native profile path in per-user Windows app storage. Keep the profile outside the application directory. Updates reuse the profile and do not need you to upload it. Keep independent backups before moving between builds. Credentials and sessions may be tied to your Windows account.

To remove a managed install, use Windows Settings → Apps → Installed apps. For a portable install, close MuseBench and remove the program folder after confirming your profile is separate. Uninstalling the app does not erase external profile folders or provider-side history. Sign out and manage connected services through their account settings.
