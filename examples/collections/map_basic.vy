# VEYXON Milestone 6.3: Basic Map Operations

use map

var scores: Map<String, i32> = map.new()

map.set(scores, "Piyush", 100)
map.set(scores, "Rahul", 85)

show map.get(scores, "Piyush")
show map.length(scores)
show map.contains(scores, "Rahul")

removed = map.remove(scores, "Rahul")
show removed
show map.contains(scores, "Rahul")
show map.length(scores)
