# VEYXON WASI Benchmark: Maps

use map

var table: Map<i32, i32> = map.new()
var i = 0
while i < 300
    map.set(table, i, i * 3 + 1)
    i = i + 1
end

var sum = 0
var j = 0
while j < 300
    sum = sum + map.get(table, j)
    j = j + 1
end

show map.length(table)
show sum
