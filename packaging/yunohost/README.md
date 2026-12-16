# Plaintext for YunoHost

[Plaintext](https://getplaintext.org) is an open-source password manager that keeps logins, passkeys, notes and files in vaults encrypted on your own devices, with post-quantum cryptography, before anything reaches a server. This package installs its server, which keeps your vaults in sync across your devices but only ever holds ciphertext.

It takes a whole domain, since the apps reach the server at a domain's root. Install Plaintext on your devices, choose **My own server** when you create your account and give it `https://your.domain`. The first account becomes the server's admin; everyone after that joins with an invite from an admin.

The package is kept in [backmeupplz/plaintext](https://github.com/backmeupplz/plaintext/tree/main/packaging/yunohost); report problems there.
