//! Asks Windows where this PC is. Only used if the user picked "follow this device".
//!
//! Windows works it out from Wi-Fi, GPS or the internet address, has its own on and off switch for
//! it, and shows its location icon while we ask. The answer is rounded to about 1 km right here,
//! and only those rounded coordinates go on to the weather services.

use cd_core::weather::{Coords, Locate, LocateError};
use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator, PositionStatus};
use windows::Foundation::TimeSpan;

/// Shows Windows' own question whether this app may know the location, if it was not answered
/// before. Call it from the window thread, right when the user turns following on. Returns at once.
/// `answered` gets whether it is allowed, maybe on another thread. Try again then.
pub fn ask(answered: impl FnOnce(bool) + Send + 'static) -> windows::core::Result<()> {
    Geolocator::RequestAccessAsync()?.when(move |answer| {
        answered(matches!(answer, Ok(GeolocationAccessStatus::Allowed)));
    })
}

/// The settings page to send people to when location is off.
pub const SETTINGS_PAGE: &str = "ms-settings:privacy-location";

pub struct Windows;

/// Windows counts time in steps of 100 nanoseconds.
fn seconds(count: i64) -> TimeSpan {
    TimeSpan { duration: count * 10_000_000 }
}

fn position(locator: &Geolocator) -> windows::core::Result<Option<Coords>> {
    // A few minutes old is fine, and saves the battery.
    let found = locator.GetGeopositionAsyncWithAgeAndTimeout(seconds(600), seconds(20))?.join()?;
    let spot = found.Coordinate()?.Point()?.Position()?;
    Ok(Coords::new(spot.Latitude, spot.Longitude))
}

impl Locate for Windows {
    fn locate(&self) -> Result<Coords, LocateError> {
        let locator = Geolocator::new().map_err(|_| LocateError::Unavailable)?;
        match position(&locator) {
            Ok(Some(at)) => Ok(at),
            Ok(None) => Err(LocateError::Unavailable),
            Err(error) => {
                // E_ACCESSDENIED, or the switch in Windows is off.
                let denied = error.code().0 as u32 == 0x8007_0005
                    || locator.LocationStatus() == Ok(PositionStatus::Disabled);
                Err(if denied { LocateError::Denied } else { LocateError::Unavailable })
            }
        }
    }
}
