# Reproducible Strings, Lists, Maps & Stdlib native showcase (M7.3)

use string
use math
use list
use map

name = "Piyush"
greeting = "Hello, {name}"
show greeting
show "Hello, " + name
show string.upper("veyxon")
show string.length("Veyxon 🚀")

var numbers: List<i32> = [10, 20, 30]
list.push(numbers, 40)
show numbers[0]
show list.length(numbers)
last = list.pop(numbers)
show last

var scores: Map<String, i32> = map.new()
map.set(scores, "Piyush", 100)
map.set(scores, "Rahul", 85)
show map.get(scores, "Piyush")
show map.length(scores)
show map.contains(scores, "Rahul")
show math.sqrt(81)
