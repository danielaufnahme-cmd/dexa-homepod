//! The algorithm problem bank for the oral-exam style drill.

pub struct AlgoProblem {
    pub id: &'static str,
    pub title: &'static str,
    pub statement: &'static str,
    /// The reference approach, for offline use and as the answer key for the model.
    pub ideal: &'static str,
    pub edges: &'static str,
    pub big_o: &'static str,
}

pub const ALGO_BANK: [AlgoProblem; 14] = [
    AlgoProblem { id: "two-sum", title: "Two Sum", statement: "Given an array of integers and a target, return the indices of two numbers that add up to the target.", ideal: "One pass with a hash map from value to index: for each x look up target - x.", edges: "Empty array, one element, duplicates (3 + 3 = 6), negatives, no solution.", big_o: "O(n) time, O(n) space" },
    AlgoProblem { id: "valid-parens", title: "Valid Parentheses", statement: "Given a string of ()[]{} decide whether the brackets are balanced and correctly nested.", ideal: "A stack: push openers, on a closer pop and compare; the stack must be empty at the end.", edges: "Empty string, a closer first, odd length, interleaved types.", big_o: "O(n) time, O(n) space" },
    AlgoProblem { id: "reverse-list", title: "Reverse a Linked List", statement: "Reverse a singly linked list in place.", ideal: "Walk with prev/curr/next pointers and flip each link.", edges: "Empty list, one node, two nodes.", big_o: "O(n) time, O(1) space" },
    AlgoProblem { id: "binary-search", title: "Binary Search", statement: "Find a target in a sorted array, return its index or -1.", ideal: "Keep lo/hi, compare the middle, halve the range; use mid = lo + (hi - lo) / 2.", edges: "Empty array, target smaller or larger than all, duplicates, integer overflow of lo + hi.", big_o: "O(log n) time, O(1) space" },
    AlgoProblem { id: "max-subarray", title: "Maximum Subarray", statement: "Find the contiguous subarray with the largest sum.", ideal: "Kadane: best ending here = max(x, best + x); track the global maximum.", edges: "All negative numbers, one element, empty input.", big_o: "O(n) time, O(1) space" },
    AlgoProblem { id: "anagrams", title: "Group Anagrams", statement: "Group a list of words so that anagrams are together.", ideal: "Key each word by its sorted letters (or a 26-count tuple) in a hash map.", edges: "Empty strings, one word, upper/lower case, unicode.", big_o: "O(n k log k) time, O(n k) space" },
    AlgoProblem { id: "fib", title: "Fibonacci", statement: "Compute the n-th Fibonacci number efficiently.", ideal: "Iterate with two variables (or memoise); fast doubling gives O(log n).", edges: "n = 0, n = 1, large n overflow, negative n.", big_o: "O(n) time, O(1) space" },
    AlgoProblem { id: "merge-intervals", title: "Merge Intervals", statement: "Merge all overlapping intervals in a list.", ideal: "Sort by start, then sweep and extend the last interval while the next start <= its end.", edges: "Empty list, touching intervals [1,2],[2,3], nested intervals, unsorted input.", big_o: "O(n log n) time, O(n) space" },
    AlgoProblem { id: "bfs-grid", title: "Shortest Path in a Grid", statement: "Find the shortest path length from the top-left to the bottom-right of a grid with walls.", ideal: "Breadth-first search with a queue and a visited set, counting levels.", edges: "Start or end is a wall, 1x1 grid, no path, large open grid.", big_o: "O(rows * cols) time and space" },
    AlgoProblem { id: "lru", title: "LRU Cache", statement: "Design a cache with get and put in O(1) that evicts the least recently used item.", ideal: "Hash map plus doubly linked list: move a node to the front on use, evict from the tail.", edges: "Capacity 1, updating an existing key, get of a missing key.", big_o: "O(1) per operation, O(capacity) space" },
    AlgoProblem { id: "palindrome", title: "Longest Palindromic Substring", statement: "Return the longest palindromic substring of a string.", ideal: "Expand around each of the 2n - 1 centres; Manacher gives O(n).", edges: "Empty string, one character, all equal characters, even-length palindromes.", big_o: "O(n²) time, O(1) space" },
    AlgoProblem { id: "cycle", title: "Cycle in a Linked List", statement: "Decide whether a linked list has a cycle, using O(1) extra memory.", ideal: "Floyd's tortoise and hare: slow moves 1, fast moves 2; they meet iff there is a cycle.", edges: "Empty list, one node pointing to itself, long tail before the cycle.", big_o: "O(n) time, O(1) space" },
    AlgoProblem { id: "topk", title: "Top K Frequent Elements", statement: "Return the k most frequent elements of an array.", ideal: "Count with a hash map, then a min-heap of size k (or bucket sort by frequency).", edges: "k larger than the number of distinct values, ties, empty array.", big_o: "O(n log k) time, O(n) space" },
    AlgoProblem { id: "knapsack", title: "0/1 Knapsack", statement: "Given item weights and values and a capacity, maximise the total value.", ideal: "Dynamic programming over capacity: dp[w] = max(dp[w], dp[w - wt] + val), iterating w downwards.", edges: "Capacity 0, item heavier than capacity, all items fit, zero values.", big_o: "O(n * W) time, O(W) space" },
];
