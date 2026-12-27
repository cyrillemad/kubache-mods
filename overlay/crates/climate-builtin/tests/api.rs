//! The API as another crate of the game sees it.

use climate::api::{self, ApiError, Change, Pos, Reading, RoomInfo, Season, Sky, Where};
use mod_api::testing::FakeHost;

#[test]
fn another_crate_reads_changes_and_subscribes() {
    api::subscribe(|host, change| match change {
        // A subscriber has the server at hand.
        Change::Jumped => _ = api::release_weather(host),
        Change::Season(_) | Change::YearSpeed(_) => {}
        Change::EventStarted(_) | Change::EventEnded(_) => {}
        Change::RoomAppeared { .. } | Change::RoomTemperature { .. } | Change::RoomGone { .. } => {}
    });
    let p: Pos = [0, 64, 0];
    let mut host = FakeHost::new();
    let level = host.level.level();
    let reading: Option<Reading> = api::temperature(&host, level, p);
    assert!(reading.is_none_or(|r| r.place != Where::Unclosed));
    let room: Option<RoomInfo> = api::room("minecraft:overworld", p);
    assert_eq!(room, None);
    assert_eq!(api::season(), None);
    assert_eq!(api::precipitation(), None);
    assert_eq!(api::wind(), None);
    assert_eq!(api::outdoor_daily_mean(&host, level, p, 0), None);
    let closed = Err(ApiError::WorldClosed);
    assert_eq!(api::set_season(&mut host, Season::Winter), closed);
    assert_eq!(api::force_weather(&mut host, Sky::Rain, None), closed);
    let bad = Err(ApiError::BadValue);
    assert_eq!(api::set_year_speed(&mut host, f64::NAN), bad);
}
