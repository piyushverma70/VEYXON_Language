# VEYXON Milestone 6.3: Typed Maps & Deterministic Iteration

use map

var ids: Map<i32, String> = map.new()
map.set(ids, 20, "Bob")
map.set(ids, 10, "Alice")
map.set(ids, 20, "Bobby")

for k in map.keys(ids)
    show "{k}: {map.get(ids, k)}"
end

var flags: Map<Bool, f64> = map.new()
map.set(flags, true, 1.5)
map.set(flags, false, 0.5)

for v in map.values(flags)
    show v
end
