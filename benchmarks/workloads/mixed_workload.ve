# M7.6 Benchmark G: Mixed Real-World Workload (Functions + Loops + Strings + Collections + Stdlib)
use list
use map
use math
use string

function score_record(idx: i32, weight: i32)
    return math.abs((idx * 17 - weight * 5) % 997)
end

var scores: Map<String, i32> = map.new()
var buckets: List<i32> = [0, 0, 0, 0, 0]
var high_names: List<String> = []

for i in 0..1500
    var s: i32 = score_record(i, (i % 9) + 1)
    var name = "rec_{i}"
    map.set(scores, name, s)
    var b: i32 = s % 5
    buckets[b] = buckets[b] + 1
    if s > 800
        list.push(high_names, string.upper(name))
    end
end

var total_high: i32 = 0
for hn in high_names
    total_high = total_high + string.length(hn)
end

var check_val: i32 = map.get(scores, "rec_250")
show list.length(high_names)
show total_high
show buckets[0] + buckets[1] + buckets[2] + buckets[3] + buckets[4]
show check_val
