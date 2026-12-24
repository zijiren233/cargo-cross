fn main() {
    let sum: u32 = (1..=100).map(|n| n * n).sum();
    println!("Hello from {sum}!");
}
