use math

function test_abs()
    assert_eq(math.abs(-7), 7)
    assert_eq(math.abs(3.5), 3.5)
end

function test_min_max()
    assert_eq(math.min(10, 4), 4)
    assert_eq(math.max(10, 4), 10)
    assert_eq(math.min(2.5, 1.5), 1.5)
    assert_eq(math.max(2.5, 1.5), 2.5)
end

function test_sqrt_and_pow()
    assert_eq(math.sqrt(25), 5.0)
    assert_eq(math.pow(2, 3), 8.0)
end
