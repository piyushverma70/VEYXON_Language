# M7.6 Heavy Native Benchmark: List Ops, Map Insert & 200k String-Key Map Lookups + COW
use list
use map

var xs: List<i32> = []
for i in 0..30000
    list.push(xs, (i * 17) % 997)
end

var sum: i32 = 0
for round in 0..10
    for i in 0..30000
        sum = (sum + xs[i]) % 1000000
    end
end

var alias: List<i32> = xs
alias[0] = 777777
var cow_ok = xs[0] != 777777

var m: Map<String, i32> = map.new()
for i in 0..2000
    map.set(m, "user_{i}", i * 5)
end

var map_sum: i32 = 0
var found: i32 = 0
for r in 0..100
    for i in 0..2000
        var k = "user_{i}"
        if map.contains(m, k)
            found = found + 1
            map_sum = (map_sum + map.get(m, k)) % 1000000
        end
    end
end

show sum
show cow_ok
show found
show map_sum
