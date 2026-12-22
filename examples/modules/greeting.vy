# Greeting helpers (demonstrates nested import)

use "math_utils.vy"

function welcome(name: String, score: i32)
    show "Welcome, {name}! Bonus score: {double(score)}"
end
