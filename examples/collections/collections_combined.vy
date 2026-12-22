# VEYXON Milestone 6.3: Combined List & Map Program

use list
use map

function sum_values(nums: List<i32>)
    var total = 0
    for n in nums
        total = total + n
    end
    return total
end

var scores: Map<String, i32> = map.new()
map.set(scores, "Alice", 90)
map.set(scores, "Bob", 75)
map.set(scores, "Charlie", 85)

var names: List<String> = map.keys(scores)
list.push(names, "Diana")
map.set(scores, "Diana", 95)

vals = map.values(scores)
show list.length(names)
show sum_values(vals)

if map.remove(scores, "Bob")
    show "Removed Bob"
end
show map.length(scores)
