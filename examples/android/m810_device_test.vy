use math
use string
use list
use map
use time

function fib(n: i32)
    if n <= 1
        return n
    end
    return fib(n - 1) + fib(n - 2)
end

# 1. Integer & floating-point arithmetic
a = 15
b = 27
show "int: {a + b}"
x = 3.5
y = 2.0
show "float: {x * y}"

# 2. Functions
show "fib(8): {fib(8)}"

# 3. Strings & interpolation
greeting = string.upper("veyxon mobile")
show "str: {greeting} len={string.length(greeting)}"

# 4. Lists & Maps
var nums: List<i32> = [10, 20, 30]
list.push(nums, 40)
show "list_len: {list.length(nums)} item1: {nums[1]}"

var scores: Map<String, i32> = map.new()
map.set(scores, "alpha", 100)
map.set(scores, "beta", 200)
show "map_alpha: {map.get(scores, "alpha")} map_len: {map.length(scores)}"

# 5. Math stdlib
show "sqrt(81): {math.sqrt(81.0)} abs(-9): {math.abs(-9)}"

# 6. Time functionality (non-deterministic timestamp; verify > 0)
t_now = time.now()
show "time_ok: {t_now > 1700000000.0}"

# 7. Memory allocation & release loop
var i = 0
var acc = 0
while i < 200
    var tmp: List<i32> = [i, i + 1, i + 2]
    list.push(tmp, i + 3)
    acc = acc + tmp[3]
    i = i + 1
end
show "loop_acc: {acc}"
