use map

var m: Map<i32, i32> = map.new()
for i in 0..500
    map.set(m, i * 13, i * 7)
end
var total = 0
for i in 0..500
    if map.contains(m, i * 13)
        total = total + map.get(m, i * 13)
    end
end
for i in 0..200
    discard = map.remove(m, i * 13)
end
show "{total}:{map.length(m)}"
