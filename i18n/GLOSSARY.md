# Plaintext translation glossary

Binding for every app and every translator (board #1668). Every `i18n/<lang>.json` uses these words for these terms. To change a term, change it here first, then everywhere it is used in that language.

## Rules

1. **Write native UI text, not a word-for-word copy.** Each string should read as if it had been written in that language, using that language's usual wording for Settings, Sign in, Copy, Cancel, Save and so on. The memory is keyed by the English text, so each English string has **one** translation per language that every app shares. Where Apple and Google/Microsoft word something differently, the term below is the choice. An app may still show the OS's own string for system controls the OS draws itself (menus, share sheets).
2. **Match the English tone.** Plaintext is plain, warm and specific. Explanations are full, short sentences, and buttons are short labels ("Copy password", "Share vault", "Save"). Never blame the person. Text that runs past about two lines is split into short paragraphs, as in English.
3. **Keep security claims exactly as strong as the English.** Never strengthen or weaken one. "Can't read" stays "can't read", not "will never be able to read" or "won't read". "Nobody can recover it" stays an absolute statement. "Sees" and "can't see" keep their meaning. "Post-quantum" stays "post-quantum", not "quantum-proof" or "unbreakable".
4. **Never translate these:** Plaintext, Plaintext Cloud, Watchtower, Face ID, Touch ID, Windows Hello, YubiKey, ML-KEM-768, X25519, X25519MLKEM768, ML-DSA-65, Ed25519, AES, TOTP, WebAuthn, FIDO2, MCP, HTTPS, QR, PDF, CSV, JSON and other file formats, URLs, email addresses, CLI commands and flags (`plaintext run`, `--reveal`), key prefixes (`ptk_…`, `A1-`) and anything in backticks. Keep them in Latin script, including in Arabic, Hindi, Thai, CJK and Cyrillic text. Inflect around a name rather than changing it ("в Plaintext", "Plaintext’e", "Plaintextの"). The command line and the MCP server stay in English.
5. **Emergency Kit and Secret Key are translated** in every language, and the same words must be used in every string. 1Password's German and French help pages also say Geheimschlüssel and clé secrète. The kit's PDF is still English in every app. So in two places the translation must add the English name once, in parentheses: the Emergency Kit step's heading, e.g. "Notfall-Kit (Emergency Kit)", and the label of the field where the Secret Key is typed or scanned. Nowhere else. When the PDF is localized, it must use these same terms.
6. **Keep placeholders exactly as written.** `{name}`, `{n}`, `{vault}` and similar keep their braces and their spelling, and may move anywhere in the sentence. Don't translate them, add them or drop them. `tools/i18n.py check` fails on a mismatch. Keep `\n`, `…` (one character), `·` and HTML entities as they are.
7. **Every string with `{n}` gets its CLDR plural forms**, as listed in the conventions table and enforced by `tools/i18n.py`. Write each form as a full sentence that reads naturally for its numbers. Never write "(s)".
8. **Use one form of address per language, as given in the table below.** Where the language allows it, prefer wording with no pronoun at all (an imperative, or an impersonal form).
9. **Follow the language's own typography**: quotes, spacing before punctuation, full-width punctuation and apostrophes, as in the table. Use typographic quotes and apostrophes (’), never straight ASCII ones, in prose.
10. **Arabic is right-to-left.** Leave Latin names, codes, URLs, usernames and numbers as they are, since the apps handle bidi. Don't wrap them in Arabic quotes and don't reverse them.
11. **Item kinds, field names and vault names are data when they come from an item.** Translate built-in labels (the kinds and built-in fields the core sends). Never translate a name a person typed. The built-in vaults are stored with the names "Personal" and "Account". Copy that *describes* them uses the terms below. A vault's own name shows as it is stored.
12. **One term, one meaning.** Use the full phrase every time for Secret Key, passkey, security key and password, and never shorten one to a bare "key". Keep the two fingerprints apart: the *key fingerprint* (a person's, or a value's in Agents' "names only" mode) is never the word for the finger on a sensor. Don't use the term chosen for *sign in* for the *login* item kind.

## The website (getplaintext.org)

`tools/site.py` builds getplaintext.org's home page and docs in every language from the English pages. Its memory is `i18n/site/<lang>.json`, and the rules above hold there too, with these additions:

- **Each value is an HTML fragment** with numbered placeholders for the English markup: `<a1>…</a1>` is a link, `<b1>` and `<strong1>` are bold, `<em1>` is italic, `<code1>…</code1>` is code, `<nw1>…</nw1>` keeps its words on one line (a number with its unit, a price), and `<wbr1/>` is a line-break hint. Keep every placeholder exactly once, closed in the right order. You can move them anywhere, and a `<nw>` can wrap the matching words or be dropped. Text inside `<code>` stays exactly as written, `<wbr/>` included. Entities (`&nbsp;`, `&rarr;`, `&middot;`) stay as they are, and `tools/site.py` turns arrows around for Arabic.
- **Attribute text, page titles and meta descriptions are plain text**, with no `<`, `>` or `"`. A meta description should stay under about 160 characters, like the English.
- **Keep every number in the English, in Western digits**, including prices, dates, versions, sizes and key lengths. Write prices and dates the way your language does (`3,49 $`, `8. Dezember 2026`), but keep the US dollar amounts as they are and don't convert them.
- **This is marketing copy and documentation, not UI.** Write natural, flowing sentences in the language. Never write staccato fragments. A heading that is a whole sentence in English stays a sentence.
- **The comparison with 1Password and Bitwarden and every security claim stay exactly as strong as the English**, in both directions (rule 3). This covers who can read what, what a stolen database gives away, quantum attacks, audits and recovery.
- **The phrases in the moving cipher field** (the `data-say` keys, separated by `|`) stay short and lowercase. Keep the same number of phrases, each under about 40 characters. They are drawn with ASCII glyphs, so accents are dropped. Arabic, Hindi, Japanese, Korean, Russian, Thai, Ukrainian and Chinese keep the English phrases and never get these keys.
- **Brand names stay as they are**: product names, store names (App Store, Google Play, Chrome Web Store, Edge Add-ons), platforms (iPhone, Android, Linux), Docker, the AUR, PPA, and the names of studies, standards and algorithms (FIPS 203, X-Wing, Argon2id, USENIX Security). Use the store's own localized name where the store has one, such as "App Store" or "Google Play".
- **Privacy and terms stay English**, except the French ones at `/fr/privacy/` and `/fr/terms/`. The 404 page and `/subscribed/` stay English too.

## Conventions per language

| Code | Address | Quotes | Typography notes | Plural forms ({n}) |
|---|---|---|---|---|
| ar | Modern Standard Arabic. Masculine singular imperative in instructions (أدخل), verbal nouns on buttons (مشاركة), no أنت needed | «…» | ، ؛ ؟ Western digits as the app formats them. RTL | zero, one, two, few, many, other |
| de | **du** (lowercase dein/dich) | „…“ | No space before ? ! : | one, other |
| es | **tú** (neutral, for Spain and Latin America) | “…” | Opening ¿ and ¡ | one, other |
| fr | **vous** | « … » | Narrow no-break space (U+202F) before ? ! ; and inside « », no-break space (U+00A0) before :. Apostrophe ’ | one (0 and 1), other |
| hi | **आप** | “…” | । ends a sentence. Everyday Hindi with the English loanwords Google's Hindi uses, in Devanagari | one (0 and 1), other |
| id | **Anda** | “…” | — | other only |
| it | **tu** | “…” | Apostrophe ’ | one, other |
| ja | です・ます in sentences, no あなた. Labels are nouns or 〜する stems | 「…」 (『…』 inside) | Full-width 、。？！（）：. No space between Japanese and Latin. Long-vowel katakana (サーバー, ユーザー) | other only |
| ko | 해요체 (…해요, …하세요), no 당신 | “…” (‘…’ inside) | Half-width punctuation, normal word spacing | other only |
| nl | **je/jij** | “…” | — | one, other |
| pl | **ty** (informal imperatives: „Wpisz”, „Zapisz”), never Pan/Pani | „…” | — | one, few, many, other |
| pt-BR | **você** | “…” | — | one (0 and 1), other |
| pt-PT | Formal, with no pronoun: 3rd-person imperatives («Introduza», «Toque») and possessive *o seu*. Never *você* or *tu* | «…» | European spelling and vocabulary (ecrã, ficheiro, definições, utilizador) | one, other |
| ru | **вы** (lowercase) | «…» („…“ inside) | е, not ё. Spaced em dash — | one, few, many, other |
| sv | **du** | ”…” | — | one, other |
| th | Polite and neutral, คุณ only when needed, no ครับ/ค่ะ | “…” | No sentence-final period; a space separates sentences | other only |
| tr | **siz** (Girin, Kaydedin) | “…” | Apostrophe before suffixes on names: Plaintext’e, Watchtower’da | one, other |
| uk | **ви** (lowercase) | «…» | Apostrophe ’ (U+2019): ім’я. Not a calque of the Russian | one, few, many, other |
| vi | **bạn** | “…” | — | other only |
| zh-Hans | **你** | “…” | Full-width ，。？！：；（）. A half-width space between Han and Latin or digits (使用 Face ID), none next to full-width punctuation | other only |
| zh-Hant | **你** (Taiwan usage: 伺服器, 裝置, 帳號) | 「…」 (『…』 inside) | Same as zh-Hans | other only |

## Terms

What each term means in Plaintext. The tables give each language's word in this order.

| # | English | Meaning |
|---|---|---|
| 1 | vault | An encrypted collection of items that can be shared |
| 2 | item | One entry in a vault (any kind) |
| 3 | login | The item kind: a saved username and password for a site. Not the act of signing in |
| 4 | username | — |
| 5 | password | — |
| 6 | Secret Key | The 128-bit account key printed on the Emergency Kit, starting with `A1-`. The server never sees it |
| 7 | Emergency Kit | The page (PDF/print) with the Secret Key, server and username |
| 8 | account | A Plaintext account on a server |
| 9 | server | Plaintext Cloud or a self-hosted server |
| 10 | sign in | Verb or button. Adds an account on this device |
| 11 | sign out | Verb or button |
| 12 | create account | Sign up |
| 13 | unlock | Open the vaults on this device with a password or biometrics |
| 14 | lock | Close them again (verb) |
| 15 | auto-lock | The setting |
| 16 | share | Verb: share a vault or an item with a person |
| 17 | share link | A link that opens one item |
| 18 | people | Who a vault is shared with. The admin's People page lists the server's users; where the language needs another word for that, the cell gives it |
| 19 | member | One person (or agent) in a vault |
| 20 | invite / invite code | — |
| 21 | verify / verified | Confirm a person's key by comparing fingerprints |
| 22 | key fingerprint | A person's key fingerprint, compared to verify them. Never the biometric |
| 23 | fingerprint (biometric) | The finger on a sensor, for unlocking |
| 24 | Face ID / Touch ID | Apple's names, kept |
| 25 | passkey | A WebAuthn passkey saved in an item |
| 26 | security key | A hardware key such as a YubiKey |
| 27 | one-time code | The TOTP code |
| 28 | recovery code | A site's backup code for two-factor |
| 29 | Watchtower | The page that checks for breached, weak and reused passwords. Kept |
| 30 | breach | A data breach at a site |
| 31 | breached password | A password found in a known breach |
| 32 | weak password | — |
| 33 | reused password | Used in more than one item |
| 34 | Inbox | Items shared with you and agents' requests, waiting for you |
| 35 | Agents | AI agents given access to vaults |
| 36 | Archive / archive | The list, and the verb (hidden but kept) |
| 37 | Recently Deleted | The trash. Items stay there for 30 days |
| 38 | Favorites / favorite | — |
| 39 | tag | — |
| 40 | field | A labelled value in an item |
| 41 | section | A titled group of fields |
| 42 | Secure Note | The item kind |
| 43 | notes | An item's notes field |
| 44 | attachment | A file attached to an item |
| 45 | sync | — |
| 46 | device | — |
| 47 | Settings | — |
| 48 | clipboard | — |
| 49 | autofill / fill | — |
| 50 | password generator | — |
| 51 | generate | Verb |
| 52 | memorable password | Made of words |
| 53 | strength | Of a password |
| 54 | post-quantum | Literal. Not "quantum-proof" |
| 55 | end-to-end encrypted | — |
| 56 | encrypted / encrypt | Use the cryptographic word, not a colloquial one |
| 57 | ciphertext | — |
| 58 | your own server (self-hosted) | — |
| 59 | Account vault | Built-in vault, stored as "Account", holding the Plaintext login itself. Never shared |
| 60 | Personal vault | Built-in vault, stored as "Personal" |
| 61 | Send feedback | Button |

## Translations

### ar — العربية

| # | English | Translation |
|---|---|---|
| 1 | vault | خزنة |
| 2 | item | عنصر |
| 3 | login | بيانات تسجيل الدخول |
| 4 | username | اسم المستخدم |
| 5 | password | كلمة المرور |
| 6 | Secret Key | المفتاح السري |
| 7 | Emergency Kit | مجموعة الطوارئ |
| 8 | account | حساب |
| 9 | server | خادم |
| 10 | sign in | تسجيل الدخول |
| 11 | sign out | تسجيل الخروج |
| 12 | create account | إنشاء حساب |
| 13 | unlock | فتح القفل |
| 14 | lock | قفل |
| 15 | auto-lock | القفل التلقائي |
| 16 | share | مشاركة |
| 17 | share link | رابط مشاركة |
| 18 | people | الأشخاص |
| 19 | member | عضو |
| 20 | invite / invite code | دعوة / رمز الدعوة |
| 21 | verify / verified | تحقّق / تم التحقق |
| 22 | key fingerprint | بصمة المفتاح |
| 23 | fingerprint (biometric) | بصمة الإصبع |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | مفتاح المرور |
| 26 | security key | مفتاح الأمان |
| 27 | one-time code | رمز لمرة واحدة |
| 28 | recovery code | رمز الاسترداد |
| 29 | Watchtower | Watchtower |
| 30 | breach | تسريب بيانات |
| 31 | breached password | كلمة مرور مسرّبة |
| 32 | weak password | كلمة مرور ضعيفة |
| 33 | reused password | كلمة مرور مكرّرة |
| 34 | Inbox | صندوق الوارد |
| 35 | Agents | الوكلاء |
| 36 | Archive / archive | الأرشيف / أرشفة |
| 37 | Recently Deleted | المحذوفة مؤخرًا |
| 38 | Favorites / favorite | المفضلة / إضافة إلى المفضلة |
| 39 | tag | وسم |
| 40 | field | حقل |
| 41 | section | قسم |
| 42 | Secure Note | ملاحظة آمنة |
| 43 | notes | ملاحظات |
| 44 | attachment | مرفق |
| 45 | sync | مزامنة |
| 46 | device | جهاز |
| 47 | Settings | الإعدادات |
| 48 | clipboard | الحافظة |
| 49 | autofill / fill | الملء التلقائي / ملء |
| 50 | password generator | مولّد كلمات المرور |
| 51 | generate | توليد |
| 52 | memorable password | كلمة مرور سهلة التذكر |
| 53 | strength | القوة |
| 54 | post-quantum | ما بعد الكم (تشفير ما بعد الكم) |
| 55 | end-to-end encrypted | مشفّر تمامًا بين الطرفين |
| 56 | encrypted / encrypt | مشفّر / تشفير |
| 57 | ciphertext | نص مشفّر |
| 58 | your own server (self-hosted) | خادمك الخاص (استضافة ذاتية) |
| 59 | Account vault | خزنة الحساب |
| 60 | Personal vault | الخزنة الشخصية |
| 61 | Send feedback | إرسال تعليقات (not ملاحظات, which is "notes") |

### de — Deutsch

| # | English | Translation |
|---|---|---|
| 1 | vault | Tresor |
| 2 | item | Eintrag |
| 3 | login | Login (das) |
| 4 | username | Benutzername |
| 5 | password | Passwort |
| 6 | Secret Key | Geheimschlüssel |
| 7 | Emergency Kit | Notfall-Kit |
| 8 | account | Konto |
| 9 | server | Server |
| 10 | sign in | Anmelden |
| 11 | sign out | Abmelden |
| 12 | create account | Konto erstellen |
| 13 | unlock | Entsperren |
| 14 | lock | Sperren |
| 15 | auto-lock | Automatisch sperren |
| 16 | share | Teilen |
| 17 | share link | Freigabelink |
| 18 | people | Personen |
| 19 | member | Mitglied |
| 20 | invite / invite code | Einladen / Einladungscode |
| 21 | verify / verified | Verifizieren / verifiziert |
| 22 | key fingerprint | Schlüssel-Fingerabdruck |
| 23 | fingerprint (biometric) | Fingerabdruck |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | Passkey |
| 26 | security key | Sicherheitsschlüssel |
| 27 | one-time code | Einmalcode |
| 28 | recovery code | Wiederherstellungscode |
| 29 | Watchtower | Watchtower |
| 30 | breach | Datenleck |
| 31 | breached password | kompromittiertes Passwort |
| 32 | weak password | schwaches Passwort |
| 33 | reused password | mehrfach verwendetes Passwort |
| 34 | Inbox | Posteingang |
| 35 | Agents | Agenten |
| 36 | Archive / archive | Archiv / archivieren |
| 37 | Recently Deleted | Zuletzt gelöscht |
| 38 | Favorites / favorite | Favoriten / Favorit |
| 39 | tag | Tag |
| 40 | field | Feld |
| 41 | section | Abschnitt |
| 42 | Secure Note | Sichere Notiz |
| 43 | notes | Notizen |
| 44 | attachment | Anhang |
| 45 | sync | Synchronisieren / Synchronisierung |
| 46 | device | Gerät |
| 47 | Settings | Einstellungen |
| 48 | clipboard | Zwischenablage |
| 49 | autofill / fill | Automatisch ausfüllen / ausfüllen |
| 50 | password generator | Passwortgenerator |
| 51 | generate | Generieren |
| 52 | memorable password | einprägsames Passwort |
| 53 | strength | Stärke |
| 54 | post-quantum | Post-Quanten- (Post-Quanten-Kryptografie) |
| 55 | end-to-end encrypted | Ende-zu-Ende-verschlüsselt |
| 56 | encrypted / encrypt | verschlüsselt / verschlüsseln |
| 57 | ciphertext | Geheimtext |
| 58 | your own server (self-hosted) | dein eigener Server (selbst gehostet) |
| 59 | Account vault | Konto-Tresor |
| 60 | Personal vault | Persönlicher Tresor |
| 61 | Send feedback | Feedback senden |

### es — Español

| # | English | Translation |
|---|---|---|
| 1 | vault | bóveda |
| 2 | item | elemento |
| 3 | login | credencial |
| 4 | username | nombre de usuario |
| 5 | password | contraseña |
| 6 | Secret Key | clave secreta |
| 7 | Emergency Kit | kit de emergencia |
| 8 | account | cuenta |
| 9 | server | servidor |
| 10 | sign in | Iniciar sesión |
| 11 | sign out | Cerrar sesión |
| 12 | create account | Crear cuenta |
| 13 | unlock | Desbloquear |
| 14 | lock | Bloquear |
| 15 | auto-lock | Bloqueo automático |
| 16 | share | Compartir |
| 17 | share link | enlace para compartir |
| 18 | people | personas |
| 19 | member | miembro |
| 20 | invite / invite code | Invitar / código de invitación |
| 21 | verify / verified | Verificar / verificado |
| 22 | key fingerprint | huella de la clave |
| 23 | fingerprint (biometric) | huella digital |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | llave de acceso |
| 26 | security key | llave de seguridad |
| 27 | one-time code | código de un solo uso |
| 28 | recovery code | código de recuperación |
| 29 | Watchtower | Watchtower |
| 30 | breach | filtración de datos |
| 31 | breached password | contraseña filtrada |
| 32 | weak password | contraseña débil |
| 33 | reused password | contraseña reutilizada |
| 34 | Inbox | Bandeja de entrada |
| 35 | Agents | Agentes |
| 36 | Archive / archive | Archivados / archivar (not “Archivo”, which reads as “file”) |
| 37 | Recently Deleted | Eliminados recientemente |
| 38 | Favorites / favorite | Favoritos / favorito |
| 39 | tag | etiqueta |
| 40 | field | campo |
| 41 | section | sección |
| 42 | Secure Note | Nota segura |
| 43 | notes | notas |
| 44 | attachment | archivo adjunto |
| 45 | sync | Sincronizar / sincronización |
| 46 | device | dispositivo |
| 47 | Settings | Configuración |
| 48 | clipboard | portapapeles |
| 49 | autofill / fill | Autocompletar / rellenar |
| 50 | password generator | generador de contraseñas |
| 51 | generate | Generar |
| 52 | memorable password | contraseña fácil de recordar |
| 53 | strength | fortaleza |
| 54 | post-quantum | poscuántico |
| 55 | end-to-end encrypted | cifrado de extremo a extremo |
| 56 | encrypted / encrypt | cifrado / cifrar (not “encriptado”) |
| 57 | ciphertext | texto cifrado |
| 58 | your own server (self-hosted) | tu propio servidor (autoalojado) |
| 59 | Account vault | bóveda de la cuenta |
| 60 | Personal vault | bóveda personal |
| 61 | Send feedback | Enviar comentarios |

### fr — Français

| # | English | Translation |
|---|---|---|
| 1 | vault | coffre |
| 2 | item | élément |
| 3 | login | identifiant (≠ nom d’utilisateur) |
| 4 | username | nom d’utilisateur |
| 5 | password | mot de passe |
| 6 | Secret Key | clé secrète |
| 7 | Emergency Kit | kit d’urgence |
| 8 | account | compte |
| 9 | server | serveur |
| 10 | sign in | Se connecter |
| 11 | sign out | Se déconnecter |
| 12 | create account | Créer un compte |
| 13 | unlock | Déverrouiller |
| 14 | lock | Verrouiller |
| 15 | auto-lock | Verrouillage automatique |
| 16 | share | Partager |
| 17 | share link | lien de partage |
| 18 | people | personnes |
| 19 | member | membre |
| 20 | invite / invite code | Inviter / code d’invitation |
| 21 | verify / verified | Vérifier / vérifié |
| 22 | key fingerprint | empreinte de clé |
| 23 | fingerprint (biometric) | empreinte digitale |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | clé d’accès |
| 26 | security key | clé de sécurité |
| 27 | one-time code | code à usage unique |
| 28 | recovery code | code de récupération |
| 29 | Watchtower | Watchtower |
| 30 | breach | fuite de données |
| 31 | breached password | mot de passe compromis |
| 32 | weak password | mot de passe faible |
| 33 | reused password | mot de passe réutilisé |
| 34 | Inbox | Boîte de réception |
| 35 | Agents | Agents |
| 36 | Archive / archive | Archives / archiver |
| 37 | Recently Deleted | Suppressions récentes |
| 38 | Favorites / favorite | Favoris / favori |
| 39 | tag | étiquette |
| 40 | field | champ |
| 41 | section | section |
| 42 | Secure Note | Note sécurisée |
| 43 | notes | notes |
| 44 | attachment | pièce jointe |
| 45 | sync | Synchroniser / synchronisation |
| 46 | device | appareil |
| 47 | Settings | Paramètres |
| 48 | clipboard | presse-papiers |
| 49 | autofill / fill | Remplissage automatique / remplir |
| 50 | password generator | générateur de mots de passe |
| 51 | generate | Générer |
| 52 | memorable password | mot de passe mémorisable |
| 53 | strength | robustesse |
| 54 | post-quantum | post-quantique |
| 55 | end-to-end encrypted | chiffré de bout en bout |
| 56 | encrypted / encrypt | chiffré / chiffrer (never “crypté”) |
| 57 | ciphertext | texte chiffré |
| 58 | your own server (self-hosted) | votre propre serveur (auto-hébergé) |
| 59 | Account vault | coffre du compte |
| 60 | Personal vault | coffre personnel |
| 61 | Send feedback | Envoyer des commentaires |

### hi — हिन्दी

| # | English | Translation |
|---|---|---|
| 1 | vault | वॉल्ट |
| 2 | item | आइटम |
| 3 | login | लॉगिन |
| 4 | username | उपयोगकर्ता नाम |
| 5 | password | पासवर्ड |
| 6 | Secret Key | सीक्रेट कुंजी |
| 7 | Emergency Kit | इमरजेंसी किट |
| 8 | account | खाता |
| 9 | server | सर्वर |
| 10 | sign in | साइन इन करें |
| 11 | sign out | साइन आउट करें |
| 12 | create account | खाता बनाएं |
| 13 | unlock | अनलॉक करें |
| 14 | lock | लॉक करें |
| 15 | auto-lock | ऑटो-लॉक |
| 16 | share | शेयर करें |
| 17 | share link | शेयर लिंक |
| 18 | people | लोग |
| 19 | member | सदस्य |
| 20 | invite / invite code | आमंत्रित करें / आमंत्रण कोड |
| 21 | verify / verified | सत्यापित करें / सत्यापित |
| 22 | key fingerprint | कुंजी फ़िंगरप्रिंट |
| 23 | fingerprint (biometric) | फ़िंगरप्रिंट |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | पासकी |
| 26 | security key | सुरक्षा कुंजी |
| 27 | one-time code | वन-टाइम कोड |
| 28 | recovery code | रिकवरी कोड |
| 29 | Watchtower | Watchtower |
| 30 | breach | डेटा लीक |
| 31 | breached password | लीक हुआ पासवर्ड |
| 32 | weak password | कमज़ोर पासवर्ड |
| 33 | reused password | दोबारा इस्तेमाल किया गया पासवर्ड |
| 34 | Inbox | इनबॉक्स |
| 35 | Agents | एजेंट |
| 36 | Archive / archive | आर्काइव / आर्काइव करें |
| 37 | Recently Deleted | हाल ही में मिटाए गए |
| 38 | Favorites / favorite | पसंदीदा / पसंदीदा में जोड़ें |
| 39 | tag | टैग |
| 40 | field | फ़ील्ड |
| 41 | section | सेक्शन |
| 42 | Secure Note | सुरक्षित नोट |
| 43 | notes | नोट |
| 44 | attachment | अटैचमेंट |
| 45 | sync | सिंक करें / सिंक |
| 46 | device | डिवाइस |
| 47 | Settings | सेटिंग |
| 48 | clipboard | क्लिपबोर्ड |
| 49 | autofill / fill | ऑटोफ़िल / भरें |
| 50 | password generator | पासवर्ड जनरेटर |
| 51 | generate | जनरेट करें |
| 52 | memorable password | आसानी से याद रहने वाला पासवर्ड |
| 53 | strength | मज़बूती |
| 54 | post-quantum | पोस्ट-क्वांटम |
| 55 | end-to-end encrypted | एंड-टू-एंड एन्क्रिप्टेड |
| 56 | encrypted / encrypt | एन्क्रिप्ट किया गया / एन्क्रिप्ट करें |
| 57 | ciphertext | सिफ़रटेक्स्ट |
| 58 | your own server (self-hosted) | आपका अपना सर्वर (सेल्फ़-होस्टेड) |
| 59 | Account vault | खाता वॉल्ट |
| 60 | Personal vault | निजी वॉल्ट |
| 61 | Send feedback | फ़ीडबैक भेजें |

### id — Bahasa Indonesia

| # | English | Translation |
|---|---|---|
| 1 | vault | brankas |
| 2 | item | item |
| 3 | login | info masuk |
| 4 | username | nama pengguna |
| 5 | password | kata sandi |
| 6 | Secret Key | kunci rahasia |
| 7 | Emergency Kit | Kit Darurat |
| 8 | account | akun |
| 9 | server | server |
| 10 | sign in | Masuk |
| 11 | sign out | Keluar |
| 12 | create account | Buat akun |
| 13 | unlock | Buka kunci |
| 14 | lock | Kunci |
| 15 | auto-lock | Kunci otomatis |
| 16 | share | Bagikan |
| 17 | share link | tautan berbagi |
| 18 | people | orang |
| 19 | member | anggota |
| 20 | invite / invite code | Undang / kode undangan |
| 21 | verify / verified | Verifikasi / terverifikasi |
| 22 | key fingerprint | sidik jari kunci |
| 23 | fingerprint (biometric) | sidik jari |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | kunci sandi |
| 26 | security key | kunci keamanan |
| 27 | one-time code | kode sekali pakai |
| 28 | recovery code | kode pemulihan |
| 29 | Watchtower | Watchtower |
| 30 | breach | kebocoran data |
| 31 | breached password | kata sandi bocor |
| 32 | weak password | kata sandi lemah |
| 33 | reused password | kata sandi yang dipakai ulang |
| 34 | Inbox | Kotak Masuk |
| 35 | Agents | Agen |
| 36 | Archive / archive | Arsip / arsipkan |
| 37 | Recently Deleted | Baru Dihapus |
| 38 | Favorites / favorite | Favorit / jadikan favorit |
| 39 | tag | tag |
| 40 | field | kolom |
| 41 | section | bagian |
| 42 | Secure Note | Catatan Aman |
| 43 | notes | catatan |
| 44 | attachment | lampiran |
| 45 | sync | Sinkronkan / sinkronisasi |
| 46 | device | perangkat |
| 47 | Settings | Pengaturan |
| 48 | clipboard | papan klip |
| 49 | autofill / fill | Isi otomatis / isi |
| 50 | password generator | pembuat kata sandi |
| 51 | generate | Buat |
| 52 | memorable password | kata sandi yang mudah diingat |
| 53 | strength | kekuatan |
| 54 | post-quantum | pascakuantum |
| 55 | end-to-end encrypted | terenkripsi end-to-end |
| 56 | encrypted / encrypt | terenkripsi / enkripsi |
| 57 | ciphertext | teks terenkripsi |
| 58 | your own server (self-hosted) | server Anda sendiri (self-hosted) |
| 59 | Account vault | brankas akun |
| 60 | Personal vault | brankas pribadi |
| 61 | Send feedback | Kirim masukan |

### it — Italiano

| # | English | Translation |
|---|---|---|
| 1 | vault | cassaforte |
| 2 | item | elemento |
| 3 | login | login |
| 4 | username | nome utente |
| 5 | password | password |
| 6 | Secret Key | chiave segreta |
| 7 | Emergency Kit | kit di emergenza |
| 8 | account | account |
| 9 | server | server |
| 10 | sign in | Accedi |
| 11 | sign out | Esci |
| 12 | create account | Crea account |
| 13 | unlock | Sblocca |
| 14 | lock | Blocca |
| 15 | auto-lock | Blocco automatico |
| 16 | share | Condividi |
| 17 | share link | link di condivisione |
| 18 | people | persone |
| 19 | member | membro |
| 20 | invite / invite code | Invita / codice di invito |
| 21 | verify / verified | Verifica / verificato |
| 22 | key fingerprint | impronta della chiave |
| 23 | fingerprint (biometric) | impronta digitale |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | passkey |
| 26 | security key | chiave di sicurezza |
| 27 | one-time code | codice monouso |
| 28 | recovery code | codice di recupero |
| 29 | Watchtower | Watchtower |
| 30 | breach | violazione di dati |
| 31 | breached password | password compromessa |
| 32 | weak password | password debole |
| 33 | reused password | password riutilizzata |
| 34 | Inbox | In arrivo |
| 35 | Agents | Agenti |
| 36 | Archive / archive | Archivio / archivia |
| 37 | Recently Deleted | Eliminati di recente |
| 38 | Favorites / favorite | Preferiti / preferito |
| 39 | tag | tag |
| 40 | field | campo |
| 41 | section | sezione |
| 42 | Secure Note | Nota sicura |
| 43 | notes | note |
| 44 | attachment | allegato |
| 45 | sync | Sincronizza / sincronizzazione |
| 46 | device | dispositivo |
| 47 | Settings | Impostazioni |
| 48 | clipboard | appunti |
| 49 | autofill / fill | Compilazione automatica / compila |
| 50 | password generator | generatore di password |
| 51 | generate | Genera |
| 52 | memorable password | password facile da ricordare |
| 53 | strength | robustezza |
| 54 | post-quantum | post-quantistico |
| 55 | end-to-end encrypted | crittografato end-to-end |
| 56 | encrypted / encrypt | crittografato / crittografare |
| 57 | ciphertext | testo cifrato |
| 58 | your own server (self-hosted) | il tuo server (self-hosted) |
| 59 | Account vault | cassaforte dell’account |
| 60 | Personal vault | cassaforte personale |
| 61 | Send feedback | Invia feedback |

### ja — 日本語

| # | English | Translation |
|---|---|---|
| 1 | vault | 保管庫 |
| 2 | item | アイテム |
| 3 | login | ログイン |
| 4 | username | ユーザー名 |
| 5 | password | パスワード |
| 6 | Secret Key | シークレットキー |
| 7 | Emergency Kit | 緊急キット |
| 8 | account | アカウント |
| 9 | server | サーバー |
| 10 | sign in | サインイン |
| 11 | sign out | サインアウト |
| 12 | create account | アカウントを作成 |
| 13 | unlock | ロック解除 |
| 14 | lock | ロック |
| 15 | auto-lock | 自動ロック |
| 16 | share | 共有 |
| 17 | share link | 共有リンク |
| 18 | people | 共有相手 (People page: ユーザー) |
| 19 | member | メンバー |
| 20 | invite / invite code | 招待 / 招待コード |
| 21 | verify / verified | 確認 / 確認済み |
| 22 | key fingerprint | 鍵のフィンガープリント |
| 23 | fingerprint (biometric) | 指紋 |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | パスキー |
| 26 | security key | セキュリティキー |
| 27 | one-time code | ワンタイムコード |
| 28 | recovery code | リカバリーコード |
| 29 | Watchtower | Watchtower |
| 30 | breach | 情報漏洩 |
| 31 | breached password | 漏洩したパスワード |
| 32 | weak password | 弱いパスワード |
| 33 | reused password | 使い回しのパスワード |
| 34 | Inbox | 受信トレイ |
| 35 | Agents | エージェント |
| 36 | Archive / archive | アーカイブ |
| 37 | Recently Deleted | 最近削除した項目 |
| 38 | Favorites / favorite | お気に入り |
| 39 | tag | タグ |
| 40 | field | フィールド |
| 41 | section | セクション |
| 42 | Secure Note | セキュアメモ |
| 43 | notes | メモ |
| 44 | attachment | 添付ファイル |
| 45 | sync | 同期 |
| 46 | device | デバイス |
| 47 | Settings | 設定 |
| 48 | clipboard | クリップボード |
| 49 | autofill / fill | 自動入力 / 入力 |
| 50 | password generator | パスワード生成ツール |
| 51 | generate | 生成 |
| 52 | memorable password | 覚えやすいパスワード |
| 53 | strength | 強度 |
| 54 | post-quantum | ポスト量子 (ポスト量子暗号) |
| 55 | end-to-end encrypted | エンドツーエンドで暗号化 |
| 56 | encrypted / encrypt | 暗号化された / 暗号化 |
| 57 | ciphertext | 暗号文 |
| 58 | your own server (self-hosted) | 自分のサーバー (セルフホスト) |
| 59 | Account vault | アカウント保管庫 |
| 60 | Personal vault | 個人用保管庫 |
| 61 | Send feedback | フィードバックを送信 |

### ko — 한국어

| # | English | Translation |
|---|---|---|
| 1 | vault | 보관함 |
| 2 | item | 항목 |
| 3 | login | 로그인 정보 |
| 4 | username | 사용자 이름 |
| 5 | password | 비밀번호 (not 암호, which also means “cipher”) |
| 6 | Secret Key | 비밀 키 |
| 7 | Emergency Kit | 비상 키트 |
| 8 | account | 계정 |
| 9 | server | 서버 |
| 10 | sign in | 로그인 |
| 11 | sign out | 로그아웃 |
| 12 | create account | 계정 만들기 |
| 13 | unlock | 잠금 해제 |
| 14 | lock | 잠그기 |
| 15 | auto-lock | 자동 잠금 |
| 16 | share | 공유 |
| 17 | share link | 공유 링크 |
| 18 | people | 공유 대상 (People page: 사용자) |
| 19 | member | 멤버 |
| 20 | invite / invite code | 초대 / 초대 코드 |
| 21 | verify / verified | 확인 / 확인됨 |
| 22 | key fingerprint | 키 핑거프린트 |
| 23 | fingerprint (biometric) | 지문 |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | 패스키 |
| 26 | security key | 보안 키 |
| 27 | one-time code | 일회용 코드 |
| 28 | recovery code | 복구 코드 |
| 29 | Watchtower | Watchtower |
| 30 | breach | 데이터 유출 |
| 31 | breached password | 유출된 비밀번호 |
| 32 | weak password | 취약한 비밀번호 |
| 33 | reused password | 재사용된 비밀번호 |
| 34 | Inbox | 수신함 |
| 35 | Agents | 에이전트 |
| 36 | Archive / archive | 아카이브 (not 보관, too close to 보관함) |
| 37 | Recently Deleted | 최근 삭제된 항목 |
| 38 | Favorites / favorite | 즐겨찾기 |
| 39 | tag | 태그 |
| 40 | field | 필드 |
| 41 | section | 섹션 |
| 42 | Secure Note | 보안 메모 |
| 43 | notes | 메모 |
| 44 | attachment | 첨부 파일 |
| 45 | sync | 동기화 |
| 46 | device | 기기 |
| 47 | Settings | 설정 |
| 48 | clipboard | 클립보드 |
| 49 | autofill / fill | 자동 완성 / 채우기 |
| 50 | password generator | 비밀번호 생성기 |
| 51 | generate | 생성 |
| 52 | memorable password | 기억하기 쉬운 비밀번호 |
| 53 | strength | 강도 |
| 54 | post-quantum | 포스트 양자 |
| 55 | end-to-end encrypted | 종단 간 암호화 |
| 56 | encrypted / encrypt | 암호화된 / 암호화 |
| 57 | ciphertext | 암호문 |
| 58 | your own server (self-hosted) | 내 서버 (자체 호스팅) |
| 59 | Account vault | 계정 보관함 |
| 60 | Personal vault | 개인 보관함 |
| 61 | Send feedback | 피드백 보내기 |

### nl — Nederlands

| # | English | Translation |
|---|---|---|
| 1 | vault | kluis |
| 2 | item | item |
| 3 | login | login |
| 4 | username | gebruikersnaam |
| 5 | password | wachtwoord |
| 6 | Secret Key | geheime sleutel |
| 7 | Emergency Kit | noodkit |
| 8 | account | account |
| 9 | server | server |
| 10 | sign in | Inloggen |
| 11 | sign out | Uitloggen |
| 12 | create account | Account aanmaken |
| 13 | unlock | Ontgrendelen |
| 14 | lock | Vergrendelen |
| 15 | auto-lock | Automatisch vergrendelen |
| 16 | share | Delen |
| 17 | share link | deellink |
| 18 | people | personen |
| 19 | member | lid |
| 20 | invite / invite code | Uitnodigen / uitnodigingscode |
| 21 | verify / verified | Verifiëren / geverifieerd |
| 22 | key fingerprint | sleutelvingerafdruk |
| 23 | fingerprint (biometric) | vingerafdruk |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | toegangssleutel |
| 26 | security key | beveiligingssleutel |
| 27 | one-time code | eenmalige code |
| 28 | recovery code | herstelcode |
| 29 | Watchtower | Watchtower |
| 30 | breach | datalek |
| 31 | breached password | gelekt wachtwoord |
| 32 | weak password | zwak wachtwoord |
| 33 | reused password | hergebruikt wachtwoord |
| 34 | Inbox | Inbox |
| 35 | Agents | Agents |
| 36 | Archive / archive | Archief / archiveren |
| 37 | Recently Deleted | Recent verwijderd |
| 38 | Favorites / favorite | Favorieten / favoriet |
| 39 | tag | tag |
| 40 | field | veld |
| 41 | section | sectie |
| 42 | Secure Note | Beveiligde notitie |
| 43 | notes | notities |
| 44 | attachment | bijlage |
| 45 | sync | Synchroniseren / synchronisatie |
| 46 | device | apparaat |
| 47 | Settings | Instellingen |
| 48 | clipboard | klembord |
| 49 | autofill / fill | Automatisch invullen / invullen |
| 50 | password generator | wachtwoordgenerator |
| 51 | generate | Genereren |
| 52 | memorable password | makkelijk te onthouden wachtwoord |
| 53 | strength | sterkte |
| 54 | post-quantum | post-kwantum |
| 55 | end-to-end encrypted | end-to-end versleuteld |
| 56 | encrypted / encrypt | versleuteld / versleutelen |
| 57 | ciphertext | versleutelde tekst |
| 58 | your own server (self-hosted) | je eigen server (zelf gehost) |
| 59 | Account vault | accountkluis |
| 60 | Personal vault | persoonlijke kluis |
| 61 | Send feedback | Feedback sturen |

### pl — Polski

| # | English | Translation |
|---|---|---|
| 1 | vault | sejf |
| 2 | item | element |
| 3 | login | dane logowania |
| 4 | username | nazwa użytkownika |
| 5 | password | hasło |
| 6 | Secret Key | tajny klucz |
| 7 | Emergency Kit | zestaw awaryjny |
| 8 | account | konto |
| 9 | server | serwer |
| 10 | sign in | Zaloguj się |
| 11 | sign out | Wyloguj się |
| 12 | create account | Utwórz konto |
| 13 | unlock | Odblokuj |
| 14 | lock | Zablokuj |
| 15 | auto-lock | Automatyczna blokada |
| 16 | share | Udostępnij |
| 17 | share link | link do udostępniania |
| 18 | people | osoby |
| 19 | member | członek |
| 20 | invite / invite code | Zaproś / kod zaproszenia |
| 21 | verify / verified | Zweryfikuj / zweryfikowano |
| 22 | key fingerprint | odcisk klucza |
| 23 | fingerprint (biometric) | odcisk palca |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | klucz dostępu |
| 26 | security key | klucz bezpieczeństwa |
| 27 | one-time code | kod jednorazowy |
| 28 | recovery code | kod odzyskiwania |
| 29 | Watchtower | Watchtower |
| 30 | breach | wyciek danych |
| 31 | breached password | hasło z wycieku |
| 32 | weak password | słabe hasło |
| 33 | reused password | powtórzone hasło |
| 34 | Inbox | Skrzynka odbiorcza |
| 35 | Agents | Agenci |
| 36 | Archive / archive | Archiwum / archiwizuj |
| 37 | Recently Deleted | Ostatnio usunięte |
| 38 | Favorites / favorite | Ulubione / ulubiony |
| 39 | tag | tag |
| 40 | field | pole |
| 41 | section | sekcja |
| 42 | Secure Note | Bezpieczna notatka |
| 43 | notes | notatki |
| 44 | attachment | załącznik |
| 45 | sync | Synchronizuj / synchronizacja |
| 46 | device | urządzenie |
| 47 | Settings | Ustawienia |
| 48 | clipboard | schowek |
| 49 | autofill / fill | Autouzupełnianie / wypełnij |
| 50 | password generator | generator haseł |
| 51 | generate | Wygeneruj |
| 52 | memorable password | hasło łatwe do zapamiętania |
| 53 | strength | siła |
| 54 | post-quantum | postkwantowy |
| 55 | end-to-end encrypted | szyfrowany end-to-end |
| 56 | encrypted / encrypt | zaszyfrowany / zaszyfruj |
| 57 | ciphertext | szyfrogram |
| 58 | your own server (self-hosted) | własny serwer (self-hosted) |
| 59 | Account vault | sejf konta |
| 60 | Personal vault | sejf osobisty |
| 61 | Send feedback | Wyślij opinię |

### pt-BR — Português (Brasil)

| # | English | Translation |
|---|---|---|
| 1 | vault | cofre |
| 2 | item | item |
| 3 | login | login |
| 4 | username | nome de usuário |
| 5 | password | senha |
| 6 | Secret Key | chave secreta |
| 7 | Emergency Kit | kit de emergência |
| 8 | account | conta |
| 9 | server | servidor |
| 10 | sign in | Entrar |
| 11 | sign out | Sair |
| 12 | create account | Criar conta |
| 13 | unlock | Desbloquear |
| 14 | lock | Bloquear |
| 15 | auto-lock | Bloqueio automático |
| 16 | share | Compartilhar |
| 17 | share link | link de compartilhamento |
| 18 | people | pessoas |
| 19 | member | membro |
| 20 | invite / invite code | Convidar / código de convite |
| 21 | verify / verified | Verificar / verificado |
| 22 | key fingerprint | impressão digital da chave |
| 23 | fingerprint (biometric) | impressão digital |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | chave de acesso |
| 26 | security key | chave de segurança |
| 27 | one-time code | código de uso único |
| 28 | recovery code | código de recuperação |
| 29 | Watchtower | Watchtower |
| 30 | breach | vazamento de dados |
| 31 | breached password | senha vazada |
| 32 | weak password | senha fraca |
| 33 | reused password | senha reutilizada |
| 34 | Inbox | Caixa de entrada |
| 35 | Agents | Agentes |
| 36 | Archive / archive | Arquivados / arquivar (not “Arquivo”, which reads as “file”) |
| 37 | Recently Deleted | Apagados recentemente |
| 38 | Favorites / favorite | Favoritos / favoritar |
| 39 | tag | tag |
| 40 | field | campo |
| 41 | section | seção |
| 42 | Secure Note | Nota segura |
| 43 | notes | notas |
| 44 | attachment | anexo |
| 45 | sync | Sincronizar / sincronização |
| 46 | device | dispositivo |
| 47 | Settings | Configurações |
| 48 | clipboard | área de transferência |
| 49 | autofill / fill | Preenchimento automático / preencher |
| 50 | password generator | gerador de senhas |
| 51 | generate | Gerar |
| 52 | memorable password | senha fácil de lembrar |
| 53 | strength | força |
| 54 | post-quantum | pós-quântico |
| 55 | end-to-end encrypted | criptografado de ponta a ponta |
| 56 | encrypted / encrypt | criptografado / criptografar |
| 57 | ciphertext | texto cifrado |
| 58 | your own server (self-hosted) | seu próprio servidor (auto-hospedado) |
| 59 | Account vault | cofre da conta |
| 60 | Personal vault | cofre pessoal |
| 61 | Send feedback | Enviar feedback |

### pt-PT — Português (Portugal)

| # | English | Translation |
|---|---|---|
| 1 | vault | cofre |
| 2 | item | item |
| 3 | login | credencial |
| 4 | username | nome de utilizador |
| 5 | password | palavra-passe |
| 6 | Secret Key | chave secreta |
| 7 | Emergency Kit | kit de emergência |
| 8 | account | conta |
| 9 | server | servidor |
| 10 | sign in | Iniciar sessão |
| 11 | sign out | Terminar sessão |
| 12 | create account | Criar conta |
| 13 | unlock | Desbloquear |
| 14 | lock | Bloquear |
| 15 | auto-lock | Bloqueio automático |
| 16 | share | Partilhar |
| 17 | share link | ligação de partilha |
| 18 | people | pessoas |
| 19 | member | membro |
| 20 | invite / invite code | Convidar / código de convite |
| 21 | verify / verified | Verificar / verificado |
| 22 | key fingerprint | impressão digital da chave |
| 23 | fingerprint (biometric) | impressão digital |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | chave de acesso |
| 26 | security key | chave de segurança |
| 27 | one-time code | código de utilização única |
| 28 | recovery code | código de recuperação |
| 29 | Watchtower | Watchtower |
| 30 | breach | fuga de dados |
| 31 | breached password | palavra-passe comprometida |
| 32 | weak password | palavra-passe fraca |
| 33 | reused password | palavra-passe reutilizada |
| 34 | Inbox | Caixa de entrada |
| 35 | Agents | Agentes |
| 36 | Archive / archive | Arquivo / arquivar |
| 37 | Recently Deleted | Apagados recentemente |
| 38 | Favorites / favorite | Favoritos / marcar como favorito |
| 39 | tag | etiqueta |
| 40 | field | campo |
| 41 | section | secção |
| 42 | Secure Note | Nota segura |
| 43 | notes | notas |
| 44 | attachment | anexo |
| 45 | sync | Sincronizar / sincronização |
| 46 | device | dispositivo |
| 47 | Settings | Definições |
| 48 | clipboard | área de transferência |
| 49 | autofill / fill | Preenchimento automático / preencher |
| 50 | password generator | gerador de palavras-passe |
| 51 | generate | Gerar |
| 52 | memorable password | palavra-passe fácil de memorizar |
| 53 | strength | força |
| 54 | post-quantum | pós-quântico |
| 55 | end-to-end encrypted | encriptado ponto a ponto |
| 56 | encrypted / encrypt | encriptado / encriptar |
| 57 | ciphertext | texto cifrado |
| 58 | your own server (self-hosted) | o seu próprio servidor (auto-alojado) |
| 59 | Account vault | cofre da conta |
| 60 | Personal vault | cofre pessoal |
| 61 | Send feedback | Enviar comentários |

### ru — Русский

| # | English | Translation |
|---|---|---|
| 1 | vault | сейф |
| 2 | item | запись |
| 3 | login | логин (the item; username is имя пользователя) |
| 4 | username | имя пользователя |
| 5 | password | пароль |
| 6 | Secret Key | секретный ключ |
| 7 | Emergency Kit | аварийный набор |
| 8 | account | аккаунт |
| 9 | server | сервер |
| 10 | sign in | Войти |
| 11 | sign out | Выйти |
| 12 | create account | Создать аккаунт |
| 13 | unlock | Разблокировать |
| 14 | lock | Заблокировать |
| 15 | auto-lock | Автоблокировка |
| 16 | share | Поделиться (button) / открыть доступ к сейфу (a vault, to a person) |
| 17 | share link | ссылка для доступа |
| 18 | people | люди |
| 19 | member | участник |
| 20 | invite / invite code | Пригласить / код приглашения |
| 21 | verify / verified | Проверить / проверен |
| 22 | key fingerprint | отпечаток ключа |
| 23 | fingerprint (biometric) | отпечаток пальца |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | ключ доступа |
| 26 | security key | ключ безопасности |
| 27 | one-time code | одноразовый код |
| 28 | recovery code | код восстановления |
| 29 | Watchtower | Watchtower |
| 30 | breach | утечка данных |
| 31 | breached password | скомпрометированный пароль |
| 32 | weak password | ненадежный пароль |
| 33 | reused password | повторяющийся пароль |
| 34 | Inbox | Входящие |
| 35 | Agents | Агенты |
| 36 | Archive / archive | Архив / архивировать |
| 37 | Recently Deleted | Недавно удаленные |
| 38 | Favorites / favorite | Избранное / добавить в избранное |
| 39 | tag | тег |
| 40 | field | поле |
| 41 | section | раздел |
| 42 | Secure Note | Защищенная заметка |
| 43 | notes | заметки |
| 44 | attachment | вложение |
| 45 | sync | Синхронизировать / синхронизация |
| 46 | device | устройство |
| 47 | Settings | Настройки |
| 48 | clipboard | буфер обмена |
| 49 | autofill / fill | Автозаполнение / заполнить |
| 50 | password generator | генератор паролей |
| 51 | generate | Сгенерировать |
| 52 | memorable password | запоминающийся пароль |
| 53 | strength | надежность |
| 54 | post-quantum | постквантовый |
| 55 | end-to-end encrypted | со сквозным шифрованием |
| 56 | encrypted / encrypt | зашифрованный / зашифровать |
| 57 | ciphertext | шифротекст |
| 58 | your own server (self-hosted) | собственный сервер |
| 59 | Account vault | сейф аккаунта |
| 60 | Personal vault | личный сейф |
| 61 | Send feedback | Отправить отзыв |

### sv — Svenska

| # | English | Translation |
|---|---|---|
| 1 | vault | valv |
| 2 | item | objekt |
| 3 | login | inloggning |
| 4 | username | användarnamn |
| 5 | password | lösenord |
| 6 | Secret Key | hemlig nyckel |
| 7 | Emergency Kit | nödkit |
| 8 | account | konto |
| 9 | server | server |
| 10 | sign in | Logga in |
| 11 | sign out | Logga ut |
| 12 | create account | Skapa konto |
| 13 | unlock | Lås upp |
| 14 | lock | Lås |
| 15 | auto-lock | Autolås |
| 16 | share | Dela |
| 17 | share link | delningslänk |
| 18 | people | personer |
| 19 | member | medlem |
| 20 | invite / invite code | Bjud in / inbjudningskod |
| 21 | verify / verified | Verifiera / verifierad |
| 22 | key fingerprint | nyckelfingeravtryck |
| 23 | fingerprint (biometric) | fingeravtryck |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | lösennyckel |
| 26 | security key | säkerhetsnyckel |
| 27 | one-time code | engångskod |
| 28 | recovery code | återställningskod |
| 29 | Watchtower | Watchtower |
| 30 | breach | dataläcka |
| 31 | breached password | läckt lösenord |
| 32 | weak password | svagt lösenord |
| 33 | reused password | återanvänt lösenord |
| 34 | Inbox | Inkorg |
| 35 | Agents | Agenter |
| 36 | Archive / archive | Arkiv / arkivera |
| 37 | Recently Deleted | Nyligen raderade |
| 38 | Favorites / favorite | Favoriter / favorit |
| 39 | tag | tagg |
| 40 | field | fält |
| 41 | section | avsnitt |
| 42 | Secure Note | Säker anteckning |
| 43 | notes | anteckningar |
| 44 | attachment | bilaga |
| 45 | sync | Synkronisera / synkronisering |
| 46 | device | enhet |
| 47 | Settings | Inställningar |
| 48 | clipboard | urklipp |
| 49 | autofill / fill | Autofyll / fyll i |
| 50 | password generator | lösenordsgenerator |
| 51 | generate | Generera |
| 52 | memorable password | lösenord som är lätt att minnas |
| 53 | strength | styrka |
| 54 | post-quantum | postkvant- (postkvantkryptografi) |
| 55 | end-to-end encrypted | totalsträckskrypterad |
| 56 | encrypted / encrypt | krypterad / kryptera |
| 57 | ciphertext | chiffertext |
| 58 | your own server (self-hosted) | din egen server (egenhostad) |
| 59 | Account vault | kontovalv |
| 60 | Personal vault | personligt valv |
| 61 | Send feedback | Skicka feedback |

### th — ไทย

| # | English | Translation |
|---|---|---|
| 1 | vault | ตู้นิรภัย |
| 2 | item | รายการ |
| 3 | login | ข้อมูลเข้าสู่ระบบ |
| 4 | username | ชื่อผู้ใช้ |
| 5 | password | รหัสผ่าน |
| 6 | Secret Key | คีย์ลับ |
| 7 | Emergency Kit | ชุดฉุกเฉิน |
| 8 | account | บัญชี |
| 9 | server | เซิร์ฟเวอร์ |
| 10 | sign in | ลงชื่อเข้าใช้ |
| 11 | sign out | ออกจากระบบ |
| 12 | create account | สร้างบัญชี |
| 13 | unlock | ปลดล็อก |
| 14 | lock | ล็อก |
| 15 | auto-lock | ล็อกอัตโนมัติ |
| 16 | share | แชร์ |
| 17 | share link | ลิงก์แชร์ |
| 18 | people | บุคคล |
| 19 | member | สมาชิก |
| 20 | invite / invite code | เชิญ / รหัสเชิญ |
| 21 | verify / verified | ยืนยัน / ยืนยันแล้ว |
| 22 | key fingerprint | ลายนิ้วมือคีย์ |
| 23 | fingerprint (biometric) | ลายนิ้วมือ |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | พาสคีย์ |
| 26 | security key | คีย์ความปลอดภัย |
| 27 | one-time code | รหัสใช้ครั้งเดียว |
| 28 | recovery code | รหัสกู้คืน |
| 29 | Watchtower | Watchtower |
| 30 | breach | ข้อมูลรั่วไหล |
| 31 | breached password | รหัสผ่านที่รั่วไหล |
| 32 | weak password | รหัสผ่านที่ไม่รัดกุม |
| 33 | reused password | รหัสผ่านที่ใช้ซ้ำ |
| 34 | Inbox | กล่องขาเข้า |
| 35 | Agents | เอเจนต์ |
| 36 | Archive / archive | ที่เก็บถาวร / เก็บถาวร |
| 37 | Recently Deleted | ที่ลบล่าสุด |
| 38 | Favorites / favorite | รายการโปรด |
| 39 | tag | แท็ก |
| 40 | field | ช่อง |
| 41 | section | ส่วน |
| 42 | Secure Note | โน้ตที่ปลอดภัย |
| 43 | notes | โน้ต |
| 44 | attachment | ไฟล์แนบ |
| 45 | sync | ซิงค์ |
| 46 | device | อุปกรณ์ |
| 47 | Settings | การตั้งค่า |
| 48 | clipboard | คลิปบอร์ด |
| 49 | autofill / fill | ป้อนอัตโนมัติ / ป้อน |
| 50 | password generator | ตัวสร้างรหัสผ่าน |
| 51 | generate | สร้าง |
| 52 | memorable password | รหัสผ่านที่จำง่าย |
| 53 | strength | ความรัดกุม |
| 54 | post-quantum | หลังควอนตัม |
| 55 | end-to-end encrypted | เข้ารหัสจากต้นทางถึงปลายทาง |
| 56 | encrypted / encrypt | เข้ารหัสแล้ว / เข้ารหัส |
| 57 | ciphertext | ข้อความที่เข้ารหัส |
| 58 | your own server (self-hosted) | เซิร์ฟเวอร์ของคุณเอง (โฮสต์เอง) |
| 59 | Account vault | ตู้นิรภัยบัญชี |
| 60 | Personal vault | ตู้นิรภัยส่วนตัว |
| 61 | Send feedback | ส่งความคิดเห็น |

### tr — Türkçe

| # | English | Translation |
|---|---|---|
| 1 | vault | kasa |
| 2 | item | öğe |
| 3 | login | giriş bilgisi |
| 4 | username | kullanıcı adı |
| 5 | password | parola (not şifre, which also means “cipher”, except in the App Store's and Google Play's name, *Şifre Yöneticisi*, as people search for it) |
| 6 | Secret Key | gizli anahtar |
| 7 | Emergency Kit | acil durum kiti |
| 8 | account | hesap |
| 9 | server | sunucu |
| 10 | sign in | Oturum aç |
| 11 | sign out | Oturumu kapat |
| 12 | create account | Hesap oluştur |
| 13 | unlock | Kilidi aç |
| 14 | lock | Kilitle |
| 15 | auto-lock | Otomatik kilit |
| 16 | share | Paylaş |
| 17 | share link | paylaşım bağlantısı |
| 18 | people | kişiler |
| 19 | member | üye |
| 20 | invite / invite code | Davet et / davet kodu |
| 21 | verify / verified | Doğrula / doğrulandı |
| 22 | key fingerprint | anahtar parmak izi |
| 23 | fingerprint (biometric) | parmak izi |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | geçiş anahtarı |
| 26 | security key | güvenlik anahtarı |
| 27 | one-time code | tek kullanımlık kod |
| 28 | recovery code | kurtarma kodu |
| 29 | Watchtower | Watchtower |
| 30 | breach | veri sızıntısı |
| 31 | breached password | sızdırılmış parola |
| 32 | weak password | zayıf parola |
| 33 | reused password | tekrar kullanılan parola |
| 34 | Inbox | Gelen Kutusu |
| 35 | Agents | Ajanlar |
| 36 | Archive / archive | Arşiv / arşivle |
| 37 | Recently Deleted | Son Silinenler |
| 38 | Favorites / favorite | Favoriler / favorilere ekle |
| 39 | tag | etiket |
| 40 | field | alan |
| 41 | section | bölüm |
| 42 | Secure Note | Güvenli Not |
| 43 | notes | notlar |
| 44 | attachment | ek |
| 45 | sync | Eşzamanla / eşzamanlama |
| 46 | device | cihaz |
| 47 | Settings | Ayarlar |
| 48 | clipboard | pano |
| 49 | autofill / fill | Otomatik doldurma / doldur |
| 50 | password generator | parola oluşturucu |
| 51 | generate | Oluştur |
| 52 | memorable password | akılda kalıcı parola |
| 53 | strength | güç |
| 54 | post-quantum | kuantum sonrası |
| 55 | end-to-end encrypted | uçtan uca şifreli |
| 56 | encrypted / encrypt | şifreli / şifrele |
| 57 | ciphertext | şifreli metin |
| 58 | your own server (self-hosted) | kendi sunucunuz (self-hosted) |
| 59 | Account vault | hesap kasası |
| 60 | Personal vault | kişisel kasa |
| 61 | Send feedback | Geri bildirim gönder |

### uk — Українська

| # | English | Translation |
|---|---|---|
| 1 | vault | сейф |
| 2 | item | запис (an item; account is always обліковий запис, never just запис) |
| 3 | login | логін (the item; username is ім’я користувача) |
| 4 | username | ім’я користувача |
| 5 | password | пароль |
| 6 | Secret Key | секретний ключ |
| 7 | Emergency Kit | аварійний набір |
| 8 | account | обліковий запис |
| 9 | server | сервер |
| 10 | sign in | Увійти |
| 11 | sign out | Вийти |
| 12 | create account | Створити обліковий запис |
| 13 | unlock | Розблокувати |
| 14 | lock | Заблокувати |
| 15 | auto-lock | Автоблокування |
| 16 | share | Поділитися (button) / надати доступ до сейфа (a vault, to a person) |
| 17 | share link | посилання для доступу |
| 18 | people | люди |
| 19 | member | учасник |
| 20 | invite / invite code | Запросити / код запрошення |
| 21 | verify / verified | Перевірити / перевірено |
| 22 | key fingerprint | відбиток ключа |
| 23 | fingerprint (biometric) | відбиток пальця |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | ключ доступу |
| 26 | security key | ключ безпеки |
| 27 | one-time code | одноразовий код |
| 28 | recovery code | код відновлення |
| 29 | Watchtower | Watchtower |
| 30 | breach | витік даних |
| 31 | breached password | скомпрометований пароль |
| 32 | weak password | ненадійний пароль |
| 33 | reused password | повторно використаний пароль |
| 34 | Inbox | Вхідні |
| 35 | Agents | Агенти |
| 36 | Archive / archive | Архів / архівувати |
| 37 | Recently Deleted | Нещодавно видалені |
| 38 | Favorites / favorite | Обране / додати в обране |
| 39 | tag | тег |
| 40 | field | поле |
| 41 | section | розділ |
| 42 | Secure Note | Захищена нотатка |
| 43 | notes | нотатки |
| 44 | attachment | вкладення |
| 45 | sync | Синхронізувати / синхронізація |
| 46 | device | пристрій |
| 47 | Settings | Налаштування |
| 48 | clipboard | буфер обміну |
| 49 | autofill / fill | Автозаповнення / заповнити |
| 50 | password generator | генератор паролів |
| 51 | generate | Згенерувати |
| 52 | memorable password | пароль, який легко запам’ятати |
| 53 | strength | надійність |
| 54 | post-quantum | постквантовий |
| 55 | end-to-end encrypted | з наскрізним шифруванням |
| 56 | encrypted / encrypt | зашифрований / зашифрувати |
| 57 | ciphertext | шифротекст |
| 58 | your own server (self-hosted) | власний сервер |
| 59 | Account vault | сейф облікового запису |
| 60 | Personal vault | особистий сейф |
| 61 | Send feedback | Надіслати відгук |

### vi — Tiếng Việt

| # | English | Translation |
|---|---|---|
| 1 | vault | kho |
| 2 | item | mục |
| 3 | login | thông tin đăng nhập |
| 4 | username | tên người dùng |
| 5 | password | mật khẩu |
| 6 | Secret Key | khóa bí mật |
| 7 | Emergency Kit | bộ khẩn cấp |
| 8 | account | tài khoản |
| 9 | server | máy chủ |
| 10 | sign in | Đăng nhập |
| 11 | sign out | Đăng xuất |
| 12 | create account | Tạo tài khoản |
| 13 | unlock | Mở khóa |
| 14 | lock | Khóa |
| 15 | auto-lock | Tự động khóa |
| 16 | share | Chia sẻ |
| 17 | share link | liên kết chia sẻ |
| 18 | people | người được chia sẻ (People page: người dùng) |
| 19 | member | thành viên |
| 20 | invite / invite code | Mời / mã mời |
| 21 | verify / verified | Xác minh / đã xác minh |
| 22 | key fingerprint | dấu vân tay khóa |
| 23 | fingerprint (biometric) | vân tay |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | khóa truy cập |
| 26 | security key | khóa bảo mật |
| 27 | one-time code | mã dùng một lần |
| 28 | recovery code | mã khôi phục |
| 29 | Watchtower | Watchtower |
| 30 | breach | rò rỉ dữ liệu |
| 31 | breached password | mật khẩu bị lộ |
| 32 | weak password | mật khẩu yếu |
| 33 | reused password | mật khẩu dùng lại |
| 34 | Inbox | Hộp thư đến |
| 35 | Agents | Tác nhân |
| 36 | Archive / archive | Lưu trữ / lưu trữ |
| 37 | Recently Deleted | Đã xóa gần đây |
| 38 | Favorites / favorite | Mục ưa thích / thêm vào mục ưa thích |
| 39 | tag | thẻ |
| 40 | field | trường |
| 41 | section | phần |
| 42 | Secure Note | Ghi chú bảo mật |
| 43 | notes | ghi chú |
| 44 | attachment | tệp đính kèm |
| 45 | sync | Đồng bộ / đồng bộ hóa |
| 46 | device | thiết bị |
| 47 | Settings | Cài đặt |
| 48 | clipboard | bảng nhớ tạm |
| 49 | autofill / fill | Tự động điền / điền |
| 50 | password generator | trình tạo mật khẩu |
| 51 | generate | Tạo |
| 52 | memorable password | mật khẩu dễ nhớ |
| 53 | strength | độ mạnh |
| 54 | post-quantum | hậu lượng tử |
| 55 | end-to-end encrypted | mã hóa đầu cuối |
| 56 | encrypted / encrypt | được mã hóa / mã hóa |
| 57 | ciphertext | bản mã |
| 58 | your own server (self-hosted) | máy chủ của riêng bạn (tự vận hành) |
| 59 | Account vault | kho tài khoản |
| 60 | Personal vault | kho cá nhân |
| 61 | Send feedback | Gửi phản hồi |

### zh-Hans — 简体中文

| # | English | Translation |
|---|---|---|
| 1 | vault | 保险库 |
| 2 | item | 项目 |
| 3 | login | 登录信息 |
| 4 | username | 用户名 |
| 5 | password | 密码 |
| 6 | Secret Key | 秘密密钥 (always in full; ≠ 通行密钥, the passkey) |
| 7 | Emergency Kit | 紧急工具包 |
| 8 | account | 账户 |
| 9 | server | 服务器 |
| 10 | sign in | 登录 |
| 11 | sign out | 退出登录 |
| 12 | create account | 创建账户 |
| 13 | unlock | 解锁 |
| 14 | lock | 锁定 |
| 15 | auto-lock | 自动锁定 |
| 16 | share | 共享 |
| 17 | share link | 共享链接 |
| 18 | people | 共享对象 (People page: 用户) |
| 19 | member | 成员 |
| 20 | invite / invite code | 邀请 / 邀请码 |
| 21 | verify / verified | 验证 / 已验证 |
| 22 | key fingerprint | 密钥指纹 |
| 23 | fingerprint (biometric) | 指纹 |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | 通行密钥 |
| 26 | security key | 安全密钥 |
| 27 | one-time code | 一次性验证码 |
| 28 | recovery code | 恢复码 |
| 29 | Watchtower | Watchtower |
| 30 | breach | 数据泄露 |
| 31 | breached password | 已泄露的密码 |
| 32 | weak password | 弱密码 |
| 33 | reused password | 重复使用的密码 |
| 34 | Inbox | 收件箱 |
| 35 | Agents | 智能体 |
| 36 | Archive / archive | 归档 |
| 37 | Recently Deleted | 最近删除 |
| 38 | Favorites / favorite | 收藏 |
| 39 | tag | 标签 |
| 40 | field | 字段 |
| 41 | section | 部分 |
| 42 | Secure Note | 安全笔记 |
| 43 | notes | 备注 |
| 44 | attachment | 附件 |
| 45 | sync | 同步 |
| 46 | device | 设备 |
| 47 | Settings | 设置 |
| 48 | clipboard | 剪贴板 |
| 49 | autofill / fill | 自动填充 / 填充 |
| 50 | password generator | 密码生成器 |
| 51 | generate | 生成 |
| 52 | memorable password | 易记密码 |
| 53 | strength | 强度 |
| 54 | post-quantum | 后量子 |
| 55 | end-to-end encrypted | 端到端加密 |
| 56 | encrypted / encrypt | 已加密 / 加密 |
| 57 | ciphertext | 密文 |
| 58 | your own server (self-hosted) | 你自己的服务器（自托管） |
| 59 | Account vault | 账户保险库 |
| 60 | Personal vault | 个人保险库 |
| 61 | Send feedback | 发送反馈 |

### zh-Hant — 繁體中文

| # | English | Translation |
|---|---|---|
| 1 | vault | 保險庫 |
| 2 | item | 項目 |
| 3 | login | 登入資料 |
| 4 | username | 使用者名稱 |
| 5 | password | 密碼 |
| 6 | Secret Key | 秘密金鑰 (always in full; ≠ 密碼金鑰, the passkey) |
| 7 | Emergency Kit | 緊急工具包 |
| 8 | account | 帳號 |
| 9 | server | 伺服器 |
| 10 | sign in | 登入 |
| 11 | sign out | 登出 |
| 12 | create account | 建立帳號 |
| 13 | unlock | 解鎖 |
| 14 | lock | 鎖定 |
| 15 | auto-lock | 自動鎖定 |
| 16 | share | 分享 |
| 17 | share link | 分享連結 |
| 18 | people | 分享對象 (People page: 使用者) |
| 19 | member | 成員 |
| 20 | invite / invite code | 邀請 / 邀請碼 |
| 21 | verify / verified | 驗證 / 已驗證 |
| 22 | key fingerprint | 金鑰指紋 |
| 23 | fingerprint (biometric) | 指紋 |
| 24 | Face ID / Touch ID | Face ID / Touch ID |
| 25 | passkey | 密碼金鑰 |
| 26 | security key | 安全金鑰 |
| 27 | one-time code | 一次性驗證碼 |
| 28 | recovery code | 復原碼 |
| 29 | Watchtower | Watchtower |
| 30 | breach | 資料外洩 |
| 31 | breached password | 已外洩的密碼 |
| 32 | weak password | 弱密碼 |
| 33 | reused password | 重複使用的密碼 |
| 34 | Inbox | 收件匣 |
| 35 | Agents | 代理程式 |
| 36 | Archive / archive | 封存 |
| 37 | Recently Deleted | 最近刪除 |
| 38 | Favorites / favorite | 我的最愛 |
| 39 | tag | 標籤 |
| 40 | field | 欄位 |
| 41 | section | 區段 |
| 42 | Secure Note | 安全筆記 |
| 43 | notes | 備註 |
| 44 | attachment | 附件 |
| 45 | sync | 同步 |
| 46 | device | 裝置 |
| 47 | Settings | 設定 |
| 48 | clipboard | 剪貼簿 |
| 49 | autofill / fill | 自動填入 / 填入 |
| 50 | password generator | 密碼產生器 |
| 51 | generate | 產生 |
| 52 | memorable password | 好記的密碼 |
| 53 | strength | 強度 |
| 54 | post-quantum | 後量子 |
| 55 | end-to-end encrypted | 端對端加密 |
| 56 | encrypted / encrypt | 已加密 / 加密 |
| 57 | ciphertext | 密文 |
| 58 | your own server (self-hosted) | 你自己的伺服器（自架） |
| 59 | Account vault | 帳號保險庫 |
| 60 | Personal vault | 個人保險庫 |
| 61 | Send feedback | 傳送意見回饋 |
