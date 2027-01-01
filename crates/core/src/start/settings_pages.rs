//! The Windows 11 settings pages, with the words people really type.
//!
//! Every link is in Microsoft's list, checked against the version of 17 July 2026:
//! <https://learn.microsoft.com/windows/apps/develop/launch/launch-settings>
//! Pages that list calls deprecated or removed are left out. A page this PC does not have, such as
//! Touchpad on a desktop, opens the front of Settings instead.

pub struct Page {
    pub link: &'static str,
    pub name: &'static str,
    /// Other things people call it.
    pub words: &'static [&'static str],
}

const fn page(link: &'static str, name: &'static str, words: &'static [&'static str]) -> Page {
    Page { link, name, words }
}

#[rustfmt::skip]
pub const PAGES: &[Page] = &[
    // System
    page("ms-settings:display", "Display", &["second screen", "second monitor", "extend screen", "duplicate screen", "multiple displays", "monitor", "screen", "resolution", "screen resolution", "scale", "make text bigger", "brightness", "rotate screen", "orientation", "main monitor", "hdr"]),
    page("ms-settings:display-advanced", "Advanced display", &["refresh rate", "hertz", "hz", "144hz", "screen refresh rate", "monitor info"]),
    page("ms-settings:display-advancedgraphics", "Graphics", &["gpu", "graphics card", "gpu scheduling", "variable refresh rate", "vrr", "auto hdr", "high performance graphics"]),
    page("ms-settings:nightlight", "Night light", &["blue light", "warm screen", "yellow screen", "eye strain"]),
    page("ms-settings:sound", "Sound", &["audio", "speakers", "headphones", "headset", "output device", "microphone volume", "no sound", "volume"]),
    page("ms-settings:apps-volume", "Volume mixer", &["app volume", "sound mixer", "volume per app"]),
    page("ms-settings:sound-devices", "All sound devices", &["audio devices", "disable speaker", "manage sound devices"]),
    page("ms-settings:notifications", "Notifications", &["do not disturb", "dnd", "alerts", "popups", "banners", "toast", "stop notifications"]),
    page("ms-settings:quiethours", "Focus", &["focus assist", "focus session", "quiet hours", "concentrate"]),
    page("ms-settings:powersleep", "Power & sleep", &["battery", "power plan", "power mode", "sleep time", "screen timeout", "turn off screen", "hibernate", "energy saver", "battery saver", "lid"]),
    page("ms-settings:energyrecommendations", "Energy recommendations", &["save energy", "save power"]),
    page("ms-settings:storagesense", "Storage", &["disk space", "free up space", "full disk", "hard drive", "what is using space", "temporary files", "clean up"]),
    page("ms-settings:storagepolicies", "Storage Sense", &["automatic cleanup", "empty recycle bin automatically"]),
    page("ms-settings:storagerecommendations", "Cleanup recommendations", &["large files", "unused files", "unused apps"]),
    page("ms-settings:disksandvolumes", "Disks & volumes", &["partitions", "format drive", "drive letter", "new drive", "disk management"]),
    page("ms-settings:savelocations", "Where new content is saved", &["save location", "default save location", "change install drive"]),
    page("ms-settings:multitasking", "Multitasking", &["snap windows", "window snapping", "split screen", "virtual desktops", "alt tab", "title bar shake"]),
    page("ms-settings:activation", "Activation", &["product key", "windows key code", "license", "activate windows"]),
    page("ms-settings:troubleshoot", "Troubleshoot", &["fix problems", "troubleshooter", "something is broken"]),
    page("ms-settings:recovery", "Recovery", &["reset this pc", "reset pc", "factory reset", "advanced startup", "reinstall windows", "safe mode", "go back"]),
    page("ms-settings:project", "Projecting to this PC", &["miracast", "wireless display", "cast to this pc", "screen mirroring"]),
    page("ms-settings:remotedesktop", "Remote Desktop settings", &["rdp", "remote access", "allow remote connections"]),
    page("ms-settings:clipboard", "Clipboard", &["clipboard history", "copy and paste", "copy paste history"]),
    page("ms-settings:presence", "Presence sensing", &["lock when i leave", "wake when i approach"]),
    page("ms-settings:about", "About this PC", &["pc name", "computer name", "rename pc", "specs", "system info", "how much ram", "windows version", "device specifications"]),
    page("ms-settings:deviceencryption", "Device encryption", &["bitlocker", "encrypt drive", "encryption"]),
    page("ms-settings:developers", "For developers", &["developer mode", "dev mode", "sudo", "end task"]),
    page("ms-settings:crossdevice", "Nearby sharing", &["shared experiences", "share across devices", "airdrop", "send files nearby"]),

    // Bluetooth and devices
    page("ms-settings:bluetooth", "Bluetooth", &["pair device", "connect headphones", "connect controller", "wireless headphones", "airpods"]),
    page("ms-settings:connecteddevices", "Connected devices", &["devices", "add device"]),
    page("ms-settings:printers", "Printers & scanners", &["printer", "scanner", "add printer", "print"]),
    page("ms-settings:mobile-devices", "Mobile devices", &["phone link", "android", "iphone", "connect phone", "your phone"]),
    page("ms-settings:camera", "Cameras", &["webcam", "webcam settings"]),
    page("ms-settings:mousetouchpad", "Mouse", &["mouse speed", "pointer speed", "sensitivity", "scroll speed", "mouse acceleration", "left handed mouse", "swap mouse buttons"]),
    page("ms-settings:devices-touchpad", "Touchpad", &["trackpad", "touchpad gestures", "two finger scroll", "natural scrolling"]),
    page("ms-settings:devices-touch", "Touch", &["touch screen", "touch gestures"]),
    page("ms-settings:pen", "Pen & Windows Ink", &["stylus", "handwriting", "surface pen"]),
    page("ms-settings:autoplay", "AutoPlay", &["usb stick opens", "memory card"]),
    page("ms-settings:usb", "USB", &["usb problems", "usb notifications"]),
    page("ms-settings:typing", "Typing", &["autocorrect", "spell check", "spelling", "text suggestions"]),

    // Network and internet
    page("ms-settings:network-status", "Network & internet", &["internet", "network", "ip address", "data usage", "connection", "no internet"]),
    page("ms-settings:network-wifi", "Wi-Fi", &["wireless", "wireless network", "wifi password", "connect to wifi"]),
    page("ms-settings:network-wifisettings", "Known Wi-Fi networks", &["forget network", "saved networks", "manage known networks"]),
    page("ms-settings:network-ethernet", "Ethernet", &["wired network", "lan", "network cable", "metered connection"]),
    page("ms-settings:network-vpn", "VPN", &["add vpn"]),
    page("ms-settings:network-mobilehotspot", "Mobile hotspot", &["share internet", "tethering", "hotspot"]),
    page("ms-settings:network-airplanemode", "Airplane mode", &["flight mode", "aeroplane mode"]),
    page("ms-settings:network-proxy", "Proxy", &["proxy server"]),
    page("ms-settings:network-dialup", "Dial-up", &["modem"]),
    page("ms-settings:network-cellular", "Cellular", &["sim card", "esim", "mobile data", "5g", "lte"]),
    page("ms-settings:network-advancedsettings", "Advanced network settings", &["network adapters", "network reset", "reset network", "dns"]),

    // Personalization
    page("ms-settings:personalization", "Personalization", &["customize", "customise", "personalisation", "look"]),
    page("ms-settings:personalization-background", "Background", &["wallpaper", "desktop picture", "desktop background", "slideshow", "windows spotlight"]),
    page("ms-settings:personalization-colors", "Colors", &["colours", "dark mode", "light mode", "accent color", "accent colour", "transparency", "transparency effects"]),
    page("ms-settings:themes", "Themes", &["desktop icons", "desktop icon settings", "cursor theme"]),
    page("ms-settings:personalization-lighting", "Dynamic Lighting", &["rgb", "keyboard lights", "led lights"]),
    page("ms-settings:lockscreen", "Lock screen", &["lock screen picture", "screen saver", "screensaver", "lock screen widgets"]),
    page("ms-settings:personalization-start", "Start", &["start menu", "recommended section", "start menu settings"]),
    page("ms-settings:taskbar", "Taskbar", &["hide taskbar", "taskbar icons", "system tray", "center taskbar", "widgets button"]),
    page("ms-settings:fonts", "Fonts", &["install font", "typeface"]),
    page("ms-settings:personalization-touchkeyboard", "Touch keyboard", &["on screen keyboard", "emoji keyboard"]),

    // Apps
    page("ms-settings:appsfeatures", "Installed apps", &["uninstall", "remove app", "remove program", "delete app", "programs", "apps and features", "add or remove programs", "repair app"]),
    page("ms-settings:defaultapps", "Default apps", &["default browser", "default program", "open with", "file associations", "change browser"]),
    page("ms-settings:startupapps", "Startup apps", &["startup", "startup programs", "start with windows", "auto start", "slow startup", "boot apps"]),
    page("ms-settings:optionalfeatures", "Optional features", &["windows features", "add feature", "openssh"]),
    page("ms-settings:appsforwebsites", "Apps for websites", &["open links in app"]),
    page("ms-settings:videoplayback", "Video playback", &["hdr video", "video quality"]),

    // Accounts
    page("ms-settings:yourinfo", "Your info", &["account", "account picture", "profile picture", "microsoft account"]),
    page("ms-settings:signinoptions", "Sign-in options", &["password", "change password", "pin", "change pin", "fingerprint", "face recognition", "windows hello", "log in", "login", "passkey", "security key"]),
    page("ms-settings:emailandaccounts", "Email & accounts", &["add account", "mail account"]),
    page("ms-settings:otherusers", "Other users", &["add user", "new user", "guest account", "family", "administrator"]),
    page("ms-settings:workplace", "Access work or school", &["work account", "school account", "domain", "company account"]),
    page("ms-settings:sync", "Windows backup", &["backup", "back up", "sync settings", "onedrive backup"]),

    // Time and language
    page("ms-settings:dateandtime", "Date & time", &["clock", "time", "date", "time zone", "timezone", "wrong time", "daylight saving"]),
    page("ms-settings:regionlanguage", "Language & region", &["language", "keyboard layout", "add language", "change language", "input language", "country"]),
    page("ms-settings:regionformatting", "Region format", &["region", "date format", "24 hour clock", "time format", "first day of week"]),
    page("ms-settings:speech", "Speech", &["voice", "voice recognition", "speech language"]),

    // Gaming
    page("ms-settings:gaming-gamebar", "Game Bar", &["xbox button", "controller opens game bar", "xbox game bar"]),
    page("ms-settings:gaming-gamedvr", "Captures", &["record screen", "screen recording", "game recording", "game clips", "instant replay"]),
    page("ms-settings:gaming-gamemode", "Game Mode", &["gaming", "faster games"]),

    // Accessibility
    page("ms-settings:easeofaccess-display", "Text size", &["bigger text", "larger text", "font size", "small text"]),
    page("ms-settings:easeofaccess-visualeffects", "Visual effects", &["animations", "turn off animations", "scrollbars", "always show scrollbars"]),
    page("ms-settings:easeofaccess-mousepointer", "Mouse pointer & touch", &["cursor size", "cursor color", "bigger cursor", "mouse cursor", "pointer size"]),
    page("ms-settings:easeofaccess-cursor", "Text cursor", &["blinking cursor", "text cursor indicator"]),
    page("ms-settings:easeofaccess-magnifier", "Magnifier settings", &["zoom in", "magnifying glass"]),
    page("ms-settings:easeofaccess-colorfilter", "Color filters", &["colour filters", "color blind", "colour blind", "grayscale", "black and white screen"]),
    page("ms-settings:easeofaccess-highcontrast", "Contrast themes", &["high contrast"]),
    page("ms-settings:easeofaccess-narrator", "Narrator settings", &["screen reader", "read aloud"]),
    page("ms-settings:easeofaccess-audio", "Mono audio", &["audio accessibility", "flash screen for sound"]),
    page("ms-settings:easeofaccess-hearingaids", "Hearing devices", &["hearing aids"]),
    page("ms-settings:easeofaccess-closedcaptioning", "Captions", &["subtitles", "live captions", "closed captions"]),
    page("ms-settings:easeofaccess-speechrecognition", "Voice access", &["dictation", "voice typing", "control with voice"]),
    page("ms-settings:easeofaccess-keyboard", "Keyboard", &["sticky keys", "filter keys", "toggle keys", "print screen button"]),
    page("ms-settings:easeofaccess-mouse", "Mouse keys", &["move mouse with keyboard", "numpad mouse"]),
    page("ms-settings:easeofaccess-eyecontrol", "Eye control", &["eye tracker"]),

    // Privacy and security
    page("ms-settings:windowsdefender", "Windows Security settings", &["antivirus", "virus", "defender", "firewall", "malware"]),
    page("ms-settings:findmydevice", "Find my device", &["lost laptop", "locate device"]),
    page("ms-settings:privacy-general", "Privacy", &["advertising id", "tracking", "ads", "privacy recommendations"]),
    page("ms-settings:privacy-location", "Location access", &["location", "gps"]),
    page("ms-settings:privacy-webcam", "Camera access", &["camera permission", "camera privacy", "allow camera"]),
    page("ms-settings:privacy-microphone", "Microphone access", &["microphone", "microphone permission", "mic", "microphone privacy", "allow microphone"]),
    page("ms-settings:privacy-notifications", "Notification access", &["notification permission"]),
    page("ms-settings:privacy-broadfilesystemaccess", "File system access", &["file permission"]),
    page("ms-settings:privacy-speechtyping", "Inking & typing privacy", &["personal dictionary"]),
    page("ms-settings:privacy-feedback", "Diagnostics & feedback", &["telemetry", "diagnostic data"]),
    page("ms-settings:privacy-activityhistory", "Activity history", &["timeline"]),
    page("ms-settings:search-permissions", "Search permissions", &["safe search", "search history", "cloud search"]),
    page("ms-settings:search-moredetails", "Searching Windows", &["indexing", "index", "search indexing"]),

    // Windows Update
    page("ms-settings:windowsupdate", "Windows Update", &["update", "updates", "check for updates", "update windows", "pause updates"]),
    page("ms-settings:windowsupdate-history", "Update history", &["uninstall update", "installed updates"]),
    page("ms-settings:windowsupdate-optionalupdates", "Optional updates", &["driver updates", "drivers", "update drivers"]),
    page("ms-settings:windowsupdate-activehours", "Active hours", &["stop restarting", "restart time"]),
    page("ms-settings:windowsupdate-options", "Advanced update options", &["update options"]),
    page("ms-settings:delivery-optimization", "Delivery Optimization", &["update bandwidth", "limit download speed"]),
    page("ms-settings:windowsinsider", "Windows Insider Program", &["beta windows", "preview builds"]),
];

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn links_are_well_formed_and_listed_once() {
        let mut seen = HashSet::new();
        for page in PAGES {
            let rest = page.link.strip_prefix("ms-settings:").unwrap();
            assert!(!rest.is_empty() && rest.chars().all(|c| c.is_ascii_lowercase() || c == '-'), "{rest}");
            assert!(seen.insert(page.link), "{} is listed twice", page.link);
        }
    }

    #[test]
    fn no_word_leads_to_two_pages() {
        let mut seen = HashSet::new();
        for page in PAGES {
            for word in [page.name].iter().chain(page.words) {
                assert!(seen.insert(word.to_lowercase()), "{word} is listed twice");
            }
        }
    }
}
