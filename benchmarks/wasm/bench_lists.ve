use list

var xs: List<i32> = []
for i in 0..2000
    list.push(xs, i * 3 + 1)
end
var sum = 0
for i in 0..2000
    xs[i] = xs[i] + 1
    sum = sum + xs[i]
end
for i in 0..500
    sum = sum + list.pop(xs)
end
show "{sum}:{list.length(xs)}"
