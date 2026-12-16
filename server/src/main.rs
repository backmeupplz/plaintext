#[tokio::main]
async fn main() {
    let addr = std::env::var("PLAINTEXT_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let db_path = std::env::var("PLAINTEXT_DB").unwrap_or_else(|_| "plaintext.db".into());
    let db = plaintext_server::open_db(&db_path).expect("open database");
    let env = |k: &str| std::env::var(k).ok().filter(|s| !s.is_empty());
    let s3 = plaintext_server::S3::from_env(env).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    if std::env::args().nth(1).as_deref() == Some("move-files-to-s3") {
        let Some(s3) = &s3 else {
            eprintln!("move-files-to-s3 moves attachments to the bucket PLAINTEXT_S3_BUCKET names: set it, and the rest of PLAINTEXT_S3_*, as the server has them");
            std::process::exit(1);
        };
        match plaintext_server::move_files_to_s3(&db, s3) {
            Ok((n, bytes)) => {
                println!("moved {n} files ({bytes} bytes) to the bucket");
                // Only a server writing to the database, without PLAINTEXT_S3_*, leaves any.
                let left: i64 = db.query_row("SELECT COUNT(*) FROM files WHERE object IS NULL", [], |r| r.get(0)).expect("read database");
                if left > 0 {
                    eprintln!("{left} files are still in the database: restart the server with PLAINTEXT_S3_* set, then run this again");
                    std::process::exit(1);
                }
            }
            Err(e) => {
                eprintln!("moving files to the bucket stopped: {e} (run it again to carry on)");
                std::process::exit(1);
            }
        }
        return;
    }
    let backup_db = db_path.clone();
    std::thread::spawn(move || {
        loop {
            if let Err(e) = plaintext_server::backup_copy(&backup_db) {
                eprintln!("backup copy of {backup_db} failed: {e}");
            }
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    });
    let list = |v: Option<String>| -> Vec<String> { v.map(|v| v.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()).unwrap_or_default() };
    let cfg = plaintext_server::Config {
        setup_code: env("PLAINTEXT_SETUP_CODE"),
        open_signup: env("PLAINTEXT_SIGNUP").is_some_and(|v| v == "open"),
        hosts: env("PLAINTEXT_URL").map(|v| v.split(',').map(plaintext_core::crypto::server_host).collect()).unwrap_or_default(),
        urls: env("PLAINTEXT_URL").map(|v| v.split(',').map(|u| u.trim().to_string()).filter(|u| !u.is_empty()).collect()).unwrap_or_default(),
        quota: env("PLAINTEXT_QUOTA_MB").map(|v| v.parse::<u64>().ok().and_then(|mb| mb.checked_mul(1 << 20)).expect("PLAINTEXT_QUOTA_MB is a whole number of megabytes")),
        trust_proxy: env("PLAINTEXT_TRUST_PROXY").is_some_and(|v| v == "1"),
        hsts: env("PLAINTEXT_URL").is_some_and(|v| plaintext_server::https_url(&v)),
        limit_clock: None,
        pull_page: None,
        stage_slack: None,
        trial: env("PLAINTEXT_TRIAL_DAYS").map(|v| v.parse::<u64>().ok().filter(|&d| d > 0).and_then(|d| d.checked_mul(86400)).expect("PLAINTEXT_TRIAL_DAYS is a whole number of days, at least 1")),
        trial_quota: env("PLAINTEXT_TRIAL_QUOTA_MB").map(|v| v.parse::<u64>().ok().and_then(|mb| mb.checked_mul(1 << 20)).expect("PLAINTEXT_TRIAL_QUOTA_MB is a whole number of megabytes")),
        stripe_secret: env("PLAINTEXT_STRIPE_WEBHOOK_SECRET"),
        stripe_key: env("PLAINTEXT_STRIPE_API_KEY"),
        stripe_api: None,
        stripe_prices: list(env("PLAINTEXT_STRIPE_PRICES")),
        web_origins: std::iter::once(plaintext_server::WEB_ORIGIN.to_string())
            .chain(env("PLAINTEXT_WEB_ORIGINS").into_iter().flat_map(|v| v.split(',').map(|o| o.trim().trim_end_matches('/').to_string()).collect::<Vec<_>>()))
            .filter(|o| !o.is_empty())
            .inspect(|o| assert!(plaintext_server::web_origin_ok(o), "PLAINTEXT_WEB_ORIGINS lists origins as a browser sends them, lowercase scheme://host[:port] with nothing after it: {o:?} isn't one"))
            .collect(),
        web: env("PLAINTEXT_WEB").is_some_and(|v| v == "1"),
        web_moved: env("PLAINTEXT_WEB").is_some_and(|v| v == "moved"),
        checkout: env("PLAINTEXT_CHECKOUT_URL").inspect(|u| assert!(plaintext_server::checkout_url_ok(u), "PLAINTEXT_CHECKOUT_URL is an https:// address without a #fragment")),
        stripe_success: env("PLAINTEXT_STRIPE_SUCCESS_URL").inspect(|u| assert!(plaintext_server::checkout_url_ok(u), "PLAINTEXT_STRIPE_SUCCESS_URL is an https:// address without a #fragment")),
        stripe_managed: env("PLAINTEXT_STRIPE_MANAGED_PAYMENTS").is_some_and(|v| v == "1"),
        // `\n` starts a new line: env files and single-line editors can't hold a real one.
        notice: env("PLAINTEXT_NOTICE").map(|t| plaintext_server::notice(&t.replace("\\n", "\n"), env("PLAINTEXT_NOTICE_URL").as_deref())),
        teams: env("PLAINTEXT_TEAMS").is_some_and(|v| v == "1"),
        stats_token: env("PLAINTEXT_STATS_TOKEN").inspect(|t| assert!(t.len() >= 32, "PLAINTEXT_STATS_TOKEN is at least 32 characters")),
        purge_since: env("PLAINTEXT_PURGE_SINCE").map(|v| v.parse().expect("PLAINTEXT_PURGE_SINCE is a time in seconds since 1970")),
        mailgun: env("PLAINTEXT_MAILGUN_API_KEY").zip(env("PLAINTEXT_MAILGUN_DOMAIN")),
        mailgun_api: None,
        s3,
        stripe_portal: env("PLAINTEXT_STRIPE_PORTAL_URL")
            .inspect(|u| assert!(plaintext_core::api::manage_page(u) && u.starts_with("https://billing.stripe.com/"), "PLAINTEXT_STRIPE_PORTAL_URL is Stripe's customer portal login link, https://billing.stripe.com/p/login/...")),
        play: env("PLAINTEXT_PLAY_PACKAGE").map(|package| {
            let sa = env("PLAINTEXT_PLAY_SERVICE_ACCOUNT").expect("PLAINTEXT_PLAY_PACKAGE needs PLAINTEXT_PLAY_SERVICE_ACCOUNT: the JSON key of a service account that may read the app's purchases");
            plaintext_server::Play::new(package, list(env("PLAINTEXT_PLAY_PRODUCTS")), &sa, env("PLAINTEXT_PLAY_RTDN_SECRET")).unwrap_or_else(|e| panic!("{e}"))
        }),
        play_api: None,
        apple: env("PLAINTEXT_APPLE_BUNDLE_ID").map(|bundle_id| plaintext_server::Apple { bundle_id, products: list(env("PLAINTEXT_APPLE_PRODUCTS")) }),
        apple_root: None,
        store_tests: env("PLAINTEXT_STORE_TESTS").is_some_and(|v| v == "1"),
    };
    if cfg.play.as_ref().is_some_and(|p| p.products.is_empty()) || cfg.apple.as_ref().is_some_and(|a| a.products.is_empty()) {
        eprintln!("PLAINTEXT_PLAY_PACKAGE needs PLAINTEXT_PLAY_PRODUCTS, and PLAINTEXT_APPLE_BUNDLE_ID needs PLAINTEXT_APPLE_PRODUCTS: the subscription product ids a plan is sold under, comma-separated");
        std::process::exit(1);
    }
    if cfg.s3.is_none() && db.query_row("SELECT EXISTS(SELECT 1 FROM files WHERE object IS NOT NULL) OR EXISTS(SELECT 1 FROM held_files WHERE object IS NOT NULL)", [], |r| r.get::<_, bool>(0)).expect("read database") {
        eprintln!("this database keeps attachments in a bucket: set PLAINTEXT_S3_BUCKET and the rest of PLAINTEXT_S3_* as before");
        std::process::exit(1);
    }
    if cfg.s3.is_none() && db.query_row("SELECT EXISTS(SELECT 1 FROM gone_objects)", [], |r| r.get::<_, bool>(0)).expect("read database") {
        eprintln!("warning: deleted attachments are still waiting to be deleted from a bucket, which only happens with PLAINTEXT_S3_* set");
    }
    if env("PLAINTEXT_MAILGUN_API_KEY").is_some() != env("PLAINTEXT_MAILGUN_DOMAIN").is_some() {
        eprintln!("warning: PLAINTEXT_MAILGUN_API_KEY and PLAINTEXT_MAILGUN_DOMAIN work only together: with one unset, accounts Stripe has a customer for are never deleted");
    }
    if let Some(n) = &cfg.notice
        && (n.text.len() > plaintext_server::NOTICE_MAX || n.url.as_ref().is_some_and(|u| !plaintext_core::api::notice_link_ok(u)))
    {
        eprintln!("PLAINTEXT_NOTICE is at most {} bytes, and PLAINTEXT_NOTICE_URL a plain https:// address the apps can show (no @, \\, spaces or other characters that need escaping)", plaintext_server::NOTICE_MAX);
        std::process::exit(1);
    }
    if cfg.notice.is_none() && env("PLAINTEXT_NOTICE_URL").is_some() {
        eprintln!("warning: PLAINTEXT_NOTICE_URL does nothing without PLAINTEXT_NOTICE");
    }
    if cfg.stripe_success.is_some() && (cfg.checkout.is_some() || cfg.stripe_key.is_none() || cfg.stripe_prices.is_empty()) {
        eprintln!("PLAINTEXT_STRIPE_SUCCESS_URL makes Stripe Checkout Sessions itself: it needs PLAINTEXT_STRIPE_API_KEY and PLAINTEXT_STRIPE_PRICES, and replaces PLAINTEXT_CHECKOUT_URL");
        std::process::exit(1);
    }
    if cfg.teams && (cfg.stripe_success.is_none() || cfg.stripe_secret.is_none()) {
        eprintln!("warning: PLAINTEXT_TEAMS sells seats only with PLAINTEXT_STRIPE_SUCCESS_URL and PLAINTEXT_STRIPE_WEBHOOK_SECRET: teams can be made, but nobody can pay for one");
    }
    if cfg.trial_quota.is_some() && cfg.trial.is_none() {
        eprintln!("warning: PLAINTEXT_TRIAL_QUOTA_MB does nothing without PLAINTEXT_TRIAL_DAYS");
    }
    // The apps show the Subscribe button only for a Stripe page on Stripe's own host (`plaintext_core::api::stripe_page`).
    if let Some(u) = &cfg.checkout
        && !matches!(u.strip_prefix("https://").and_then(|r| r.split(['/', '?', '#']).next()), Some("buy.stripe.com" | "checkout.stripe.com"))
    {
        eprintln!("PLAINTEXT_CHECKOUT_URL isn't on buy.stripe.com or checkout.stripe.com, so the apps offer no Subscribe button for it (plaintext account plan still prints it)");
    }
    if cfg.stripe_secret.is_some() && cfg.stripe_prices.is_empty() {
        eprintln!("PLAINTEXT_STRIPE_WEBHOOK_SECRET needs PLAINTEXT_STRIPE_PRICES too: the Stripe price ids a plan is sold under, comma-separated");
        std::process::exit(1);
    }
    let empty = db.query_row("SELECT COUNT(*) FROM accounts", [], |r| r.get::<_, i64>(0)).expect("read database") == 0;
    if cfg.open_signup && cfg.setup_code.is_none() && empty {
        eprintln!("PLAINTEXT_SIGNUP=open needs PLAINTEXT_SETUP_CODE too while the server has no accounts, or whoever signs up first becomes the admin");
        std::process::exit(1);
    }
    // Clients take a code with a dot for an invite (`id.secret`). Only while it's still needed, so an
    // upgrade never stops a server that's past it.
    if empty && cfg.setup_code.as_ref().is_some_and(|c| c.contains('.')) {
        eprintln!("PLAINTEXT_SETUP_CODE can't contain a dot: apps would take it for an invite code");
        std::process::exit(1);
    }
    if empty && cfg.setup_code.is_none() {
        println!("No accounts yet: whoever signs up first becomes this server's admin, so create yours now");
    }
    if cfg.hosts.is_empty() {
        eprintln!("warning: PLAINTEXT_URL is not set, so only this machine (localhost) can sign in; set it to the address clients use");
    }
    let listener = tokio::net::TcpListener::bind(&addr).await.expect("bind");
    println!("plaintext listening on {addr}, database {db_path}");
    plaintext_server::serve(listener, db, cfg).await.expect("serve");
}
