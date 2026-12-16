# Plaintext for self-hosting dashboards

[Plaintext](https://getplaintext.org) is an open-source password manager that keeps logins, passkeys, notes and files in vaults encrypted on your own devices, with post-quantum cryptography, before anything reaches a server. This repository carries its server for self-hosting dashboards. It's written by each release of [backmeupplz/plaintext](https://github.com/backmeupplz/plaintext) from `packaging/`, so report problems and send changes there.

- **Umbrel:** in the App Store, open the menu, choose **Community App Stores** and add `https://github.com/backmeupplz/plaintext-apps`, then install Plaintext from it.
- **Unraid:** the template is `templates/plaintext-server.xml`, for Community Applications.
- **Cloudron:** choose **Install community app** in the App Store and give it `https://raw.githubusercontent.com/backmeupplz/plaintext-apps/main/CloudronVersions.json`, or run `cloudron install --versions-url` with that address.

Once it's running, install Plaintext on your devices, choose **My own server** when you create your account and give it the server's address. The first account becomes the server's admin; everyone after that joins with an invite from an admin. The [README](https://github.com/backmeupplz/plaintext#run-the-server) lists every setting.
