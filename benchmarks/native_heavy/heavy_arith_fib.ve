# M7.6 Heavy Native Benchmark: Checked Arithmetic, Math Intrinsics & Recursive Calls
use math

function fib(n: i32)
    if n <= 1
        return n
    end
    return fib(n - 1) + fib(n - 2)
end

var acc: i32 = 0
var i: i32 = 1
while i <= 2000000
    var a: i32 = math.min((i * 3) % 97, 80)
    var b: i32 = math.max(a, 10)
    acc = (acc + math.abs(b - 25)) % 1000000
    i = i + 1
end

var fsum: f64 = 0.0
var fx: f64 = -16.0
var k: i32 = 0
while k < 1000000
    fsum = fsum + math.abs(math.min(fx, 12.0))
    fx = fx + 0.5
    if fx > 32.0
        fx = -16.0
    end
    k = k + 1
end

show acc
show fib(35)
show fsum > 1000000.0
