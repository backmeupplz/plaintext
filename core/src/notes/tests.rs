use super::*;

/// The blocks as text with visible styling: `h2(…)`, `0•(…)`, `code(…)`, `{b:…}`, `{i:…}`, `{c:…}`, `{text->url}`.
fn look(notes: &str) -> String {
    let spans = |b: &Block| {
        b.spans
            .iter()
            .map(|s| {
                let style = [(s.bold, 'b'), (s.italic, 'i'), (s.code, 'c')].iter().filter(|(on, _)| *on).map(|(_, c)| *c).collect::<String>();
                let t = if style.is_empty() { s.text.clone() } else { format!("{{{style}:{}}}", s.text) };
                s.link.as_ref().map_or(t.clone(), |l| format!("{{{t}->{l}}}"))
            })
            .collect::<String>()
    };
    let line = |b: &Block| match b.kind {
        Kind::Text => spans(b),
        Kind::Heading => format!("h{}({})", b.level, spans(b)),
        Kind::Item => format!("{}{}({})", b.level, b.marker, spans(b)),
        Kind::Code => format!("code({})", spans(b)),
    };
    parse(notes).iter().map(line).collect::<Vec<_>>().join("|")
}

fn as_typed(notes: &str) {
    let b = parse(notes);
    assert!(b.len() == 1 && b[0].kind == Kind::Text && b[0].spans.len() == 1 && b[0].spans[0] == Span { text: notes.into(), ..Default::default() }, "{notes:?} became {b:?}");
}

#[test]
fn markdown_shows() {
    assert_eq!(look("# Server\n\nUse **this** one, *never* that.\n\n## Steps\n- first\n- `ls -la` it\n  - nested\n    more of it\n- third\n1. one\n2) two\n\nEnd"),
        "h1(Server)|Use {b:this} one, {i:never} that.|h2(Steps)|0•(first)|0•({c:ls -la} it)|1•(nested\nmore of it)|0•(third)|01.(one)|02)(two)|End");
    assert_eq!(look("***both*** and **bold with *italic*** and _under_ and __two words__."), "{bi:both} and {b:bold with }{bi:italic} and {i:under} and {b:two words}.");
    assert_eq!(look("**Status:** ok, **2FA**, **MySQL**, (*so*), **a**, *“quoted”*"), "{b:Status:} ok, {b:2FA}, {b:MySQL}, ({i:so}), {b:a}, {i:“quoted”}");
    assert_eq!(look("这是**重要**的"), "这是{b:重要}的");
    assert_eq!(look("```sh\n  a **b**\n# c\n```\nafter"), "code(  a **b**\n# c)|after");
    assert_eq!(look("- run\n  ```\n  x\n    y\n  ```"), "0•(run)|code(x\n  y)");
    assert_eq!(look("Select *Settings*, then *OK*\nSteps:\nread *all of it*"), "Select {i:Settings}, then {i:OK}\nSteps:\nread *all of it*");
    assert_eq!(look("**Pin:** *correct horse*\n* 2 eggs\n- 5 * hotel\n* ☎️ phone"), "{b:Pin:} *correct horse*|0•(2 eggs)|0•(5 * hotel)|0•(☎️ phone)");
    assert_eq!(look("- a\n      deep\n   shallow"), "0•(a\n   deep\nshallow)");
    // Its own lines keep how they're indented among themselves.
    assert_eq!(look("- server:\n    host: a\n      port: b"), "0•(server:\nhost: a\n  port: b)");
    assert_eq!(look("*see https://a.example/x* or _https://a.example/b_c_"), "{i:see }{{i:https://a.example/x}->https://a.example/x} or _{https://a.example/b_c->https://a.example/b_c}_");
    // The code wins over what's in it.
    assert_eq!(look("Password: `Xk*9_!p*Q`"), "Password: {c:Xk*9_!p*Q}");
}

/// Notes nobody wrote as Markdown look as they were typed, line breaks, blank lines and spaces included.
#[test]
fn plain_notes_stay() {
    for n in [
        "one\ntwo\n\n\nthree  four\n    five\n",
        "\n\nstarts blank",
        // Passwords and codes.
        "pw: *hunter2*\n*Xk9!pQ*\n_a_b_\na*b*c\n**\n***\n* * *\n*hUnTeR*\nPassword: *hunter*\nPIN = _secret_\nPassword: *correct horse*\n*two Xk9*",
        "#Xk9 #1 #!/bin/sh C# # 42\n#\n##",
        "ab`9x`Z ``x`` `",
        "x\\*y\\*z \\_ \\#",
        // Recovery codes.
        "1234-5678\nabcd-efgh\n- 1234 5678\n* 9876\n- 42.50\n-5\n+ 44 20 7946 0000",
        "a1b2c_d3e4f_\n_g5h6i_j7k8l\n*m9n0*\n__init__.py __main__",
        // Paths, globs, code.
        "/var/log/*.log /tmp/_x_/y C:\\_a_\\*b*\nrm *.txt *.log\nsudo rm -rf *cache dir*\ncp *jpg backup*\nfind . -name *foo -o -name bar*\nrun -v _test foo_\ncp *log /tmp/*\nSELECT *, a* FROM t\nint *a, *b; 5 * 3 * 2 = 30\n2*3*4",
        "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAAB_AAA_BBB-\n+/x==\n-----END OPENSSH PRIVATE KEY-----",
        "-----BEGIN PGP MESSAGE-----\n\nhQEMA+*_/x\n=aB3d\n-----END PGP MESSAGE-----",
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI_foo_bar_ me@host",
        // A code block nobody closed, and one with more than a language's name.
        "```\nopen",
        "* * * * * /usr/bin/backup.sh\n* 2 * * * certbot renew\n*/5 * * * * x",
        "pw: \"*secret*\"\n{\"a\":\"_foo_\"}\nexport A=\"_foo_\"\nPassword - *hunter*\nPassword:\n*correct horse*\nSELECT *a from b*",
        "```my secret\nx\n```",
        "```TOKENPART1\nTOKENPART2\n```",
        "```hunter\nx\n```",
        "> quoted\n---\n| a | b |\n~~gone~~",
    ] {
        as_typed(n);
    }
    // Numbers keep what was typed too.
    assert_eq!(look("1. 1234-5678\n2. abcd_efgh_"), "01.(1234-5678)|02.(abcd_efgh_)");
    // Windows' text box and files end lines their own way.
    assert_eq!(look("a\rb\r\nc"), "a\nb\nc");
    assert_eq!(parse(""), vec![]);
}

#[test]
fn links_show_where_they_go() {
    assert_eq!(look("see https://a.example/x_y_(z)?q=1. Then"), "see {https://a.example/x_y_(z)?q=1->https://a.example/x_y_(z)?q=1}. Then");
    assert_eq!(look("(http://a.example)"), "({http://a.example->http://a.example})");
    assert_eq!(look("[docs](https://a.example/d)"), "{docs->https://a.example/d} ({https://a.example/d->https://a.example/d})");
    assert_eq!(look("[https://bank.example](https://evil.example/)"), "{https://bank.example->https://evil.example/} ({https://evil.example/->https://evil.example/})");
    assert_eq!(look("**[a](https://a.example/)**"), "{{b:a}->https://a.example/}{b: (}{{b:https://a.example/}->https://a.example/}{b:)}");
    assert_eq!(look("mailto:bob@a.example or [Bob](mailto:bob@a.example)"), "{mailto:bob@a.example->mailto:bob@a.example} or {Bob->mailto:bob@a.example} ({mailto:bob@a.example->mailto:bob@a.example})");
    assert_eq!(look("http://[::1]:8080/x HTTPS://A.example"), "{http://[::1]:8080/x->http://[::1]:8080/x} {HTTPS://A.example->https://a.example}");
    // Only the scheme and host have no capitals that matter.
    assert_eq!(look("[https://a.example/AbC](https://a.example/aBc)"), "{https://a.example/AbC->https://a.example/aBc} ({https://a.example/aBc->https://a.example/aBc})");
    assert_eq!(look("[https://A.example/x](https://a.example/x)"), "{https://A.example/x->https://a.example/x}");
    // An id can end with a _.
    assert_eq!(look("https://a.example/dQw_"), "{https://a.example/dQw_->https://a.example/dQw_}");
    // Other letters after the host show as what's opened.
    assert_eq!(look("https://a.example/é"), "{https://a.example/é->https://a.example/%C3%A9} ({https://a.example/%C3%A9->https://a.example/%C3%A9})");
}

#[test]
fn hostile_notes_are_text() {
    for n in [
        "<script>alert(1)</script><img src=x onerror=alert(1)> &lt;b&gt;",
        "[x](javascript:alert(1)) [x](data:text/html,hi) [x](file:///etc/passwd) [x](intent://x#Intent;end) [x](JaVaScRiPt:alert(1)) [x](//evil.example)",
        "[x](https://bank.example@evil.example/) [x](https:\\\\evil.example) [x](https:evil.example) [x](https:///evil) [x](https://) [x](https://a..b/) [x](https://a.example:x/) [x](https://[evil]/)",
        // A look-alike host (Cyrillic а).
        "https://аpple.com [x](https://аpple.com/)",
        "https://user:pw@evil.example plaintext:pair:abc tel:123",
        "[x](mailto:a@b.example?subject=hi&body=x&attach=/etc/passwd)",
        "[a](https://a.example \"title\") \u{202e}".trim_end(),
        // An override could show the address backwards.
        "\u{202e}[x](https://evil.example/moc.elpmaxe.knab)",
    ] {
        assert!(parse(n).iter().flat_map(|b| &b.spans).all(|s| s.link.as_ref().is_none_or(|l| *l == s.text && l == "https://a.example")), "{n:?}: {:?}", parse(n));
    }
    // Nothing may push an address away from its label.
    for gap in ["\u{2028}\u{2028}", "    ", "\u{c}", "\u{2003}\u{2003}", "\u{3164}\u{3164}", "\u{2003}\u{fe0f}\u{2003}\u{fe0f}", " \u{200b} \u{200b}"] {
        let b = parse(&format!("[https://bank.example/{gap}x](https://evil.example/)"));
        assert!(b.iter().flat_map(|b| &b.spans).all(|s| s.link.as_ref().is_none_or(|l| !l.starts_with("https://evil") || *l == s.text)), "{gap:?}: {b:?}");
    }
    // An image is never one: its address is a link like any other.
    assert_eq!(look("![x](https://evil.example/p.png)"), "![x]({https://evil.example/p.png->https://evil.example/p.png})");
    for b in parse("[a\u{1b}](https://a.example/\u{1b}[2J) x") {
        assert!(b.spans.iter().all(|s| s.link.is_none()));
    }
}

/// Whatever a note holds, reading it is quick, and every link is one `safe_link` lets through.
#[test]
fn no_note_hangs() {
    let started = std::time::Instant::now();
    for piece in ["*a ", "**a ", "*1 ", "(*", "_a_ ", "`a ", "[", "[a](", "[a](https://a", "https://a@", "* a\n", "```a\n", "\t* a\n", "*)", "a* ", "***a*** ", "**a *b ", "h", "\u{202e}", "é*é ", "# a\n", "  \n"] {
        let n = piece.repeat(MAX_BYTES / piece.len());
        let b = parse(&n);
        assert!(b.iter().map(|b| 1 + b.spans.len()).sum::<usize>() <= MAX_PIECES, "{piece:?}");
        assert!(b.iter().flat_map(|b| &b.spans).filter_map(|s| s.link.as_deref()).all(|l| safe_link(l).as_deref() == Some(l)), "{piece:?}");
    }
    for (start, piece, end) in [("*a", "*", ""), ("`a ", "`", ""), ("**a *b __c _d ", "*", ""), ("_a", "_", "_"), ("", "(*1", "a*"), ("", "(*", " a*"), ("", "(_", " a_"), ("", "(*a ", "a*"), ("", "(*(*(*(*(*(*(*(*(*(*(*(*(*(*(*(*(*(*(*(* 1* ", ""), ("", "http://.", ""), ("", "(*_* ", ""), ("", "(*(*(*(*(*(*(*(*_* ", ""), ("", "(*\"* ", "")] {
        parse(&format!("{start}{}{end}", piece.repeat((MAX_BYTES - 20) / piece.len())));
    }
    // Unoptimized and on a busy machine too: any of them read in square time takes minutes.
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
    as_typed(&"**x** ".repeat(MAX_BYTES));
}

/// Random soup of the marks: nothing panics, and no letter or digit is ever lost.
#[test]
fn nothing_but_marks_goes() {
    const BITS: &[&str] = &["*", "**", "_", "__", "`", "```", "#", "# ", "- ", "1. ", "[", "](", ")", "(", "https://a.example/", "\n", "\n\n", " ", "  ", "é", "北", "x", "Word", "9", ".", ":", "\\", "\r", "\t", "🔑", "!"];
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize
    };
    for _ in 0..20_000 {
        let n: String = (0..1 + next() % 14).map(|_| BITS[next() % BITS.len()]).collect();
        // Not where a link adds its address.
        let shown: String = parse(&n).iter().flat_map(|b| std::iter::once(b.marker.clone()).chain(b.spans.iter().map(|s| s.text.clone()))).collect();
        let kept = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
        let (typed, shown) = (kept(&n), kept(&shown));
        if !n.contains("https") {
            assert_eq!(typed, shown, "{n:?}");
        }
    }
}
