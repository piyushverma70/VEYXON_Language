# M7.6 Benchmark E+F: Lists, Maps, Indexing, Iteration, COW & Destructions
use list
use map

var xs: List<i32> = []
for i in 0..5000
    list.push(xs, (i * 13) % 1009)
end

var read_sum: i32 = 0
for j in 0..5000
    xs[j] = xs[j] + 1
    read_sum = (read_sum + xs[j]) % 1000000
end

var cow_alias: List<i32> = xs
cow_alias[0] = 999999
var isolated_ok = xs[0] != 999999

var iter_sum: i32 = 0
for val in xs
    iter_sum = (iter_sum + val) % 1000000
end

var pop_sum: i32 = 0
for _p in 0..500
    pop_sum = (pop_sum + list.pop(xs)) % 1000000
end
var rem_val: i32 = list.remove(xs, 10)

var m: Map<String, i32> = map.new()
for i in 0..1000
    map.set(m, "key_{i}", i * 3)
end

var get_sum: i32 = 0
var hits: i32 = 0
for round in 0..8
    for i in 0..1000
        var k = "key_{i}"
        if map.contains(m, k)
            hits = hits + 1
            get_sum = (get_sum + map.get(m, k)) % 1000000
        end
    end
end

for d in 0..250
    map.remove(m, "key_{d}")
end
var ks: List<String> = map.keys(m)
var vs: List<i32> = map.values(m)

show read_sum
show isolated_ok
show iter_sum
show pop_sum
show rem_val
show hits
show get_sum
show list.length(ks)
show list.length(vs)
