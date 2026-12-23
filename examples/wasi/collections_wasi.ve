# VEYXON WASI 0.2 Collections & Standard Library Example

use math
use string
use list
use map

var nums: List<i32> = [10, 20, 30]
list.push(nums, 40)
popped = list.pop(nums)
show popped
show list.length(nums)

var total = 0
for n in nums
    total = total + n
end
show total

var scores: Map<String, i32> = map.new()
map.set(scores, "Alice", 95)
map.set(scores, "Bob", 88)
show map.get(scores, "Alice")
show map.contains(scores, "Bob")
show map.length(scores)

title = "veyxon wasi"
show string.upper(title)
show string.contains(title, "wasi")
show string.length(title)

show math.abs(-15)
show math.sqrt(25.0)
show math.pow(2.0, 8.0)
