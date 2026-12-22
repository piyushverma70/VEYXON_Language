# VEYXON WASI Benchmark: Lists

use list

var items: List<i32> = []
var i = 0
while i < 500
    list.push(items, i * 2)
    i = i + 1
end

var sum = 0
for x in items
    sum = sum + x
end

show list.length(items)
show sum
