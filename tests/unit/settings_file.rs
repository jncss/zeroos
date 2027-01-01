//! `settings.txt`.

use crate::settings::{self, Error, Permissions, Settings};

const START: &str = "wifi.country=es\nwifi.ssid=my network\nwifi.password=with = and spaces\n";

fn with(more: &str) -> Vec<u8> {
    format!("{START}{more}\n").into_bytes()
}

fn error(more: &str) -> Option<Error> {
    Settings::parse(&with(more)).err()
}

#[test]
fn the_example_can_be_used() {
    let example = include_str!("../../sd/settings-example.txt");
    assert_eq!(settings::check(example.as_bytes()), Ok(()));
    // Also with everything that is optional, once what is empty has a value.
    let whole: String = example
        .lines()
        .map(|line| match line.strip_prefix('#') {
            Some("update.key=") => "update.key=0123456789abcdef\n".into(),
            Some("admin.password=") => "admin.password=12345678\n".into(),
            Some(rest) if rest.contains('=') && !rest.starts_with(' ') => format!("{rest}\n"),
            _ => format!("{line}\n"),
        })
        .collect();
    assert_eq!(settings::check(whole.as_bytes()), Ok(()));
    let settings = Settings::parse(whole.as_bytes()).unwrap();
    assert_eq!(
        format!("{}", settings.address.unwrap()),
        "192.168.1.50/24, gateway 192.168.1.1"
    );
}

#[test]
fn settings_are_read() {
    let settings = Settings::parse(&with("")).unwrap();
    assert_eq!(settings.country, *b"ES");
    assert_eq!(settings.logins.len(), 1);
    assert_eq!(settings.logins[0].ssid, "my network");
    assert_eq!(settings.logins[0].password, "with = and spaces");
    assert_eq!(
        (&*settings.hostname, &*settings.time_server),
        ("zeroos", "pool.ntp.org")
    );
    assert!(settings.address.is_none());
    let settings = Settings::parse(&with("net.hostname=kitchen.local")).unwrap();
    assert_eq!(settings.hostname, "kitchen");
    // As some editors of Windows save it.
    let windows = format!("\u{FEFF}{}", START.replace('\n', "\r\n"));
    assert_eq!(
        Settings::parse(windows.as_bytes()).unwrap().logins[0].ssid,
        "my network"
    );
}

#[test]
fn there_can_be_a_second_network() {
    let second = "wifi.ssid2=another\nwifi.password2=";
    let settings = Settings::parse(&with(&format!("{second}12345678"))).unwrap();
    let logins: Vec<_> = settings.logins.iter().map(|login| &*login.ssid).collect();
    assert_eq!(logins, ["my network", "another"]);
    assert_eq!(settings.logins[1].password, "12345678");
    // Left blank, it is as if it was not there.
    let blank = Settings::parse(&with("wifi.ssid2=\nwifi.password2=")).unwrap();
    assert_eq!(blank.logins.len(), 1);

    assert_eq!(error("wifi.ssid2=another"), Some(Error::SecondPassword));
    assert_eq!(
        error(&format!("{second}short")),
        Some(Error::SecondPassword)
    );
    assert_eq!(error("wifi.password2=12345678"), Some(Error::SecondSsid));
    let long = format!("wifi.ssid2={}\nwifi.password2=12345678", "x".repeat(33));
    assert_eq!(error(&long), Some(Error::SecondSsid));
}

#[test]
fn wrong_settings_are_found() {
    assert_eq!(error("net.gateway=192.168.1.1"), Some(Error::Address));
    for address in [
        "192.168.1.0",
        "192.168.1.255/24",
        "192.168.1.5/31",
        "300.1.1.1",
        "x",
    ] {
        assert_eq!(
            error(&format!("net.address={address}")),
            Some(Error::Address)
        );
    }
    let gateway = "net.address=192.168.1.5\nnet.gateway=";
    assert_eq!(error(&format!("{gateway}192.168.1.1")), None);
    assert_eq!(
        error(&format!("{gateway}192.168.2.1")),
        Some(Error::Gateway)
    );
    assert_eq!(
        error(&format!("{gateway}192.168.1.5")),
        Some(Error::Gateway)
    );
    assert_eq!(error("time.zone=Europe/Nowhere"), Some(Error::Zone));
    assert_eq!(error("net.hostname=my_board"), Some(Error::HostName));
    assert_eq!(error("admin.user=admin"), Some(Error::AdminPassword));
    assert_eq!(error("admin.password=12345678"), Some(Error::AdminUser));
    assert_eq!(error("admin.port=50000"), Some(Error::AdminPort));
    assert_eq!(error("update.key=short"), Some(Error::UpdateKey));
    assert_eq!(Settings::parse(b"\xFF").err(), Some(Error::NotText));
    assert!(settings::check(&with("serial.colors=maybe")).is_err());
    assert!(settings::check(&with("programs.delay=web")).is_err());
    assert!(settings::check(&with("programs.delay=web:3601")).is_err());
    // It tells which line it is, but not what it has.
    let message = settings::check(&with("wifi.pasword=secret")).unwrap_err();
    assert!(
        message.contains("[4]") && !message.contains("secret"),
        "{message}"
    );
}

#[test]
fn programs_wait_for_what_is_asked() {
    let file = with(
        "programs.startup= web ,hello,\nprograms.network=WEB\nprograms.time=hello\n\
         programs.delay=web:5, hello : 7",
    );
    let startup: Vec<_> = settings::startup(&file).unwrap().collect();
    assert_eq!(startup, ["web", "hello"]);
    let needs = |name| {
        let needs = settings::needs(&file, name);
        (needs.network, needs.time, needs.delay)
    };
    assert_eq!(needs("web"), (true, false, 5));
    assert_eq!(needs("hello"), (false, true, 7));
    assert_eq!(needs("other"), (false, false, 0));
    assert!(settings::startup(&with("")).is_none());
    assert_eq!(
        settings::startup(&with("programs.startup="))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn programs_cannot_use_what_is_taken_away() {
    let file = with(
        "programs.no-network= WEB ,hello\nprograms.no-pins=hello\n#programs.no-files=web\n\
         programs.no-files=",
    );
    let can = |file: &[u8], name| {
        let can = settings::permissions(file, name);
        (can.network, can.pins, can.files)
    };
    assert_eq!(can(&file, "web"), (false, true, true));
    assert_eq!(can(&file, "Hello"), (false, false, true));
    assert_eq!(can(&file, "webs"), (true, true, true));
    assert_eq!(can(b"", "web"), (true, true, true));
    assert_eq!(settings::check(&file), Ok(()));
    let limited: Vec<_> = settings::limited(&file).collect();
    assert_eq!(limited, ["WEB", "hello", "hello"]);
    // Not even in a file that is not right.
    let broken = [b"# caf\xE9\n", file.as_slice()].concat();
    assert_eq!(can(&broken, "web"), (false, true, true));

    let (web, hello) = (
        settings::permissions(&file, "web"),
        settings::permissions(&with("programs.no-files=hello"), "hello"),
    );
    let both = Permissions {
        network: false,
        pins: true,
        files: false,
    };
    assert_eq!((web.and(hello), hello.and(web)), (both, both));
    assert_eq!(web.and(Permissions::ALL), web);

    // With another name, they still cannot.
    let renamed = settings::rename_program(&file, "web", Some("page")).unwrap();
    assert_eq!(can(renamed.as_bytes(), "page"), (false, true, true));
}

#[test]
fn programs_are_renamed_and_removed() {
    let file = "# web\nprograms.startup=hello,web\r\nprograms.delay=web:5,hello:1\nwifi.ssid=web\n";
    let rename = |name, new_name| settings::rename_program(file.as_bytes(), name, new_name);
    let renamed =
        "# web\nprograms.startup=hello,page\r\nprograms.delay=page:5,hello:1\nwifi.ssid=web\n";
    assert_eq!(rename("WEB", Some("page")).as_deref(), Some(renamed));
    let removed = "# web\nprograms.startup=hello\r\nprograms.delay=hello:1\nwifi.ssid=web\n";
    assert_eq!(rename("web", None).as_deref(), Some(removed));
    // The other one is already there.
    assert_eq!(rename("web", Some("hello")).as_deref(), Some(removed));
    assert_eq!(rename("other", None), None);
}

#[test]
fn changes_do_not_tell_the_values() {
    let new = with("serial.colors=yes").as_slice().to_vec();
    let new = String::from_utf8(new)
        .unwrap()
        .replace("my network", "another");
    let changes = settings::changes(&with(""), new.as_bytes());
    assert_eq!(changes, "wifi.ssid: changed\nserial.colors: added\n");
}
