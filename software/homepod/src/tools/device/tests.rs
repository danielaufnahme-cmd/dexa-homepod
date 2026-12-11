use super::units::convert_unit_value;

#[test]
fn converts_cooking_and_weather_units() {
    let (f, u) = convert_unit_value(180.0, "°C", "°F").unwrap();
    assert!((f - 356.0).abs() < 1e-4 && u == "°F");
    let (c, u) = convert_unit_value(32.0, "F", "C").unwrap();
    assert!((c - 0.0).abs() < 1e-4 && u == "°C");
    let (oz, u) = convert_unit_value(283.495, "g", "oz").unwrap();
    assert!((oz - 10.0).abs() < 1e-2 && u == "oz");
    let (ml, u) = convert_unit_value(1.5, "cups", "ml").unwrap();
    assert!((ml - 360.0).abs() < 1e-4 && u == "ml");
}
