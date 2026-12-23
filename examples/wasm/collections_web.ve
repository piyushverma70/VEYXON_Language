# VEYXON Milestone 8.2 — WebAssembly Collections, Strings & Stdlib Example

use math
use string
use list
use map

function sum_list(xs)
    var total = 0
    for x in xs
        total = total + x
    end
    return total
end

name = "Veyxon Web"
upper_name = string.upper(name)
show "Name: {upper_name} (len={string.length(name)})"
show string.contains(name, "Web")

var nums: List<i32> = [10, 20, 30]
list.push(nums, 40)
nums[1] = 25
popped = list.pop(nums)
show nums
show "sum={sum_list(nums)}, popped={popped}"

var scores: Map<String, i32> = map.new()
map.set(scores, "Zara", 88)
map.set(scores, "Alice", 95)
map.set(scores, "Bob", 91)
map.set(scores, "Alice", 99)
show scores
show map.keys(scores)
show map.values(scores)
show "Alice={map.get(scores, "Alice")}, has_zara={map.contains(scores, "Zara")}"
show math.abs(-12) + math.min(7, 3)
show math.sqrt(81)
