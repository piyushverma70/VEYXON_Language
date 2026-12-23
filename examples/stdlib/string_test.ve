use string

function test_length()
    assert_eq(string.length("VEYXON"), 6)
    assert_eq(string.length(""), 0)
    assert_eq(string.length("Veyxon 🚀"), 8)
end

function test_case_conversion()
    assert_eq(string.upper("hello"), "HELLO")
    assert_eq(string.lower("VEYXON"), "veyxon")
end

function test_contains()
    assert(string.contains("hello world", "world"))
    assert_eq(string.contains("VEYXON", "xyz"), false)
end
