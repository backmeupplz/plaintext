# Developer ID profiles

`apple/release.sh --direct` embeds these in the Mac app it signs for downloading outside the App Store
(`plaintext-macos.dmg` on each release): `mac` for the app, `mac-autofill` and `mac-safari` for its extensions. They are
the Developer ID (`MAC_APP_DIRECT`) profiles "Plaintext Developer ID", "Plaintext Developer ID AutoFill" and "Plaintext
Developer ID Safari" for certificate 5L5JFVCNA7 ("Developer ID Application: Borodutch Labs Inc.", team ACWP4F58HZ).
Nothing in them is secret: every copy of the app carries them.

They work until the certificate expires on 2028-01-03, and an App ID that gains a capability needs new ones, since a
profile grants only what the App ID had when it was made. check.sh compares an entitlements file with a profile: apple.yml
runs it on every change to the entitlements, and release.sh on what it signed. To
make new ones, POST `/v1/profiles` to the App Store Connect API with the team's API key, once per bundle id
(com.borodutch.plaintext, .autofill, .safari):

    {"data": {"type": "profiles", "attributes": {"name": "Plaintext Developer ID", "profileType": "MAC_APP_DIRECT"},
      "relationships": {"bundleId": {"data": {"type": "bundleIds", "id": "<GET /v1/bundleIds?filter[identifier]=...>"}},
        "certificates": {"data": [{"type": "certificates", "id": "<the Developer ID certificate>"}]}}}}

and save each answer's base64 `profileContent`, decoded, over the file here. A new certificate (only the Account Holder
can make one on developer.apple.com) also goes into the release workflow's DEVID_P12 and DEVID_P12_PASSWORD secrets.
