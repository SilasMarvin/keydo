use super::*;

#[test]
fn decimal_basic_increment_and_decrement() {
    assert_eq!(integer("100", 1).unwrap(), "101");
    assert_eq!(integer("100", -1).unwrap(), "99");
    assert_eq!(integer("99", 1).unwrap(), "100");
    assert_eq!(integer("100", 1000).unwrap(), "1100");
    assert_eq!(integer("-1", 1).unwrap(), "0");
    assert_eq!(integer("-1", 2).unwrap(), "1");
    assert_eq!(integer("1", -1).unwrap(), "0");
    assert_eq!(integer("1", -2).unwrap(), "-1");
}

#[test]
fn decimal_zero_padding_is_preserved_until_overflow() {
    // Width 4 with no separators: padded up to overflow.
    assert_eq!(integer("0100", 1).unwrap(), "0101");
    assert_eq!(integer("0100", -1).unwrap(), "0099");
    assert_eq!(integer("0999", 1).unwrap(), "1000");
    assert_eq!(integer("0001", -1).unwrap(), "0000");
    // Width 4 is enough for "-98": padding stays.
    assert_eq!(integer("-0099", 1).unwrap(), "-0098");
    // Width 3 is too small for "-100": padding drops.
    assert_eq!(integer("-099", -1).unwrap(), "-100");
}

#[test]
fn decimal_saturates_at_i128_bounds() {
    // i128::MAX in decimal form; incrementing past it should saturate
    // rather than overflow.
    let max = i128::MAX.to_string();
    let result = integer(&max, 1).unwrap();
    assert_eq!(result, i128::MAX.to_string());
}

#[test]
fn hex_basic_increment_and_decrement() {
    assert_eq!(integer("0x0100", 1).unwrap(), "0x0101");
    assert_eq!(integer("0x0100", -1).unwrap(), "0x00ff");
    assert_eq!(integer("0x0001", -1).unwrap(), "0x0000");
    assert_eq!(integer("0x0000", -1).unwrap(), "0x0000");
    assert_eq!(integer("0xffffffffffffffff", 1).unwrap(), "0x10000000000000000");
    assert_eq!(integer("0xffffffffffffffff", -1).unwrap(), "0xfffffffffffffffe");
}

#[test]
fn hex_letter_case_is_preserved() {
    assert_eq!(integer("0xABCDEF", 1).unwrap(), "0xABCDF0");
    assert_eq!(integer("0xabcdef", 1).unwrap(), "0xabcdf0");
    // Lower wins when counts are tied; here lower > upper so lowercase.
    assert_eq!(integer("0xAbCdEf", 1).unwrap(), "0xabcdf0");
}

#[test]
fn hex_zero_padding_is_preserved_until_overflow() {
    assert_eq!(integer("0x0001", -1).unwrap(), "0x0000");
    assert_eq!(integer("0x0fff", 1).unwrap(), "0x1000");
}

#[test]
fn hex_clamps_negative_to_zero() {
    // Non-decimal bases cannot go negative; the value is clamped at 0.
    assert_eq!(integer("0x0001", -2).unwrap(), "0x0000");
    assert_eq!(integer("0x0010", -100).unwrap(), "0x0000");
}

#[test]
fn octal_basic_increment_and_decrement() {
    assert_eq!(integer("0o0107", 1).unwrap(), "0o0110");
    assert_eq!(integer("0o0110", -1).unwrap(), "0o0107");
    assert_eq!(integer("0o0001", -1).unwrap(), "0o0000");
    assert_eq!(integer("0o7777", 1).unwrap(), "0o10000");
    assert_eq!(integer("0o0107", 10).unwrap(), "0o0121");
}

#[test]
fn binary_basic_increment_and_decrement() {
    assert_eq!(integer("0b0001", 1).unwrap(), "0b0010");
    assert_eq!(integer("0b0010", -1).unwrap(), "0b0001");
    assert_eq!(integer("0b1111", 1).unwrap(), "0b10000");
    assert_eq!(integer("0b0001", -1).unwrap(), "0b0000");
}

#[test]
fn decimal_separators_are_preserved() {
    // The original separator spacing survives an in-place increment.
    assert_eq!(integer("1_000", 1).unwrap(), "1_001");
    assert_eq!(integer("1_000_000", 1).unwrap(), "1_000_001");
}

#[test]
fn decimal_separators_added_when_value_grows() {
    // The original had no separators, so none are added on growth.
    assert_eq!(integer("999", 1).unwrap(), "1000");
    // The original had separators; on growth they extend at the same spacing.
    assert_eq!(integer("999_999", 1).unwrap(), "1_000_000");
}

#[test]
fn separators_at_edges_are_rejected() {
    assert!(integer("_100", 1).is_none());
    assert!(integer("100_", 1).is_none());
}

#[test]
fn non_numeric_input_returns_none() {
    assert!(integer("", 1).is_none());
    assert!(integer("hello", 1).is_none());
    assert!(integer("12abc", 1).is_none());
    assert!(integer("0xZZ", 1).is_none());
}
