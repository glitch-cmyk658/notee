# 代码笔记示例

@input who="world"

@py
print(f"hello {who}")
total = sum(range(1, 11))
print("1..10 =", total)
@end

@py
for i in range(3):
    print("loop", i)
@end
