# VEYXON WASI Benchmark: Strings

use string

var acc = "veyxon"
var i = 0
while i < 200
    s = "item-{i}"
    u = string.upper(s)
    if string.contains(u, "ITEM")
        acc = "{acc}:{string.length(u)}"
    end
    i = i + 1
end

show string.length(acc)
