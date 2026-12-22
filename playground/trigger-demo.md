# 定时触发示例

@trigger cron="* * * * *"
@input who="world"

@py
from datetime import datetime

print(f"[{datetime.now():%H:%M:%S}] 定时触发：{who}")
@end

这条笔记每分钟都匹配一次（`cron="* * * * *"`），用来体验 `notee daemon`、`notee triggers` 和 `notee history`。操作步骤见 [[welcome]]。
