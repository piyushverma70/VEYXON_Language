# VEYXON Milestone 6.3: Dynamic List Mutations

use list

var numbers: List<i32> = [10, 20, 30]

list.push(numbers, 40)
show list.length(numbers)

last = list.pop(numbers)
show last

removed = list.remove(numbers, 0)
show removed
show list.length(numbers)
show numbers[0]
show numbers[1]
