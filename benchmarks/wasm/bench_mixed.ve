use math
use string
use list
use map

function score_item(i, tag)
    return i * 2 + string.length(tag) + math.abs(-3)
end

var items: List<String> = []
var table: Map<String, i32> = map.new()
var checksum = 0

for i in 0..300
    key = "k{i}"
    list.push(items, key)
    val = score_item(i, key)
    map.set(table, key, val)
    checksum = checksum + map.get(table, key)
end

show "{checksum}:{list.length(items)}:{map.length(table)}"
