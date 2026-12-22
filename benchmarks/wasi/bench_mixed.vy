# VEYXON WASI Benchmark: Mixed Workload

use math
use string
use list
use map

function score_item(idx)
    return math.abs(idx * 7 - 50)
end

var scores: List<i32> = []
var labels: Map<i32, String> = map.new()

var i = 0
while i < 150
    sc = score_item(i)
    list.push(scores, sc)
    map.set(labels, i, "n={sc}")
    i = i + 1
end

var total = 0
for s in scores
    total = total + s
end

show list.length(scores)
show map.length(labels)
show string.upper(map.get(labels, 42))
show total
