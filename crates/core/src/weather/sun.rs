//! Sunrise and sunset, worked out on the PC. Good to about a minute or two.

use super::location::Coords;
use super::time::{DAY, local_day};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sun {
    Times {
        rise: i64,
        set: i64,
    },
    /// Close to the poles the sun can stay up, or down, all day.
    Up,
    Down,
}

/// `day` counts local calendar days from 1970.
pub fn on(day: i64, at: Coords) -> Sun {
    // The standard sunrise equation. Days here are counted from noon on 1 January 2000.
    let noon = (day - 10_957) as f64 + 0.0008 - at.lon() / 360.0;
    let anomaly = (357.5291 + 0.985_600_28 * noon).to_radians();
    let center = 1.9148 * anomaly.sin() + 0.02 * (2.0 * anomaly).sin() + 0.0003 * (3.0 * anomaly).sin();
    let longitude = anomaly + (center + 180.0 + 102.9372).to_radians();
    let transit = noon + 0.0053 * anomaly.sin() - 0.0069 * (2.0 * longitude).sin();
    let tilt = (longitude.sin() * 23.4397_f64.to_radians().sin()).asin();
    let lat = at.lat().to_radians();
    let cos = ((-0.833_f64).to_radians().sin() - lat.sin() * tilt.sin()) / (lat.cos() * tilt.cos());
    if cos <= -1.0 {
        return Sun::Up;
    }
    if cos >= 1.0 {
        return Sun::Down;
    }
    let half = cos.acos() / std::f64::consts::TAU;
    let unix = |days: f64| ((days + 10_957.5) * DAY as f64) as i64;
    Sun::Times { rise: unix(transit - half), set: unix(transit + half) }
}

pub fn is_up(time: i64, utc_offset: i32, at: Coords) -> bool {
    match on(local_day(time, utc_offset), at) {
        Sun::Times { rise, set } => (rise..set).contains(&time),
        Sun::Up => true,
        Sun::Down => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_published_times() {
        // Duluth, 1 January 2027: 07:53:16 to 16:30:32 in winter time.
        let Sun::Times { rise, set } = on(20_819, Coords::new(46.79, -92.1).unwrap()) else { panic!() };
        assert!((rise - 1_798_811_596).abs() < 120, "{rise}");
        assert!((set - 1_798_842_632).abs() < 120, "{set}");
    }

    #[test]
    fn copes_with_the_far_north() {
        let north = Coords::new(78.22, 15.65).unwrap();
        assert_eq!(on(20_819, north), Sun::Down);
        assert_eq!(on(20_819 + 170, north), Sun::Up);
    }
}
