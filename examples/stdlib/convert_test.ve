use convert

function test_to_number()
    assert_eq(convert.to_number("42"), 42.0)
    assert_eq(convert.to_number(" 2.5 "), 2.5)
end

function test_to_int()
    assert_eq(convert.to_int("42"), 42)
    assert_eq(convert.to_int("-7"), -7)
end

function test_to_string()
    assert_eq(convert.to_string(42), "42")
    assert_eq(convert.to_string(2.5), "2.5")
end
