#!/bin/bash
RUN=$1; COND=$2; B=$3; D=/home/user/work/r50
cat <<T
ONLY TOOL: Bash. Do not use any other tool, do not message anyone, do not read any file except those named below.

Answer a few questions about a user's chat history. The question ids are listed in $D/batches/$RUN/$B.txt. For each id, in order:
1. Run ls $D/parts/$COND/<id>.* to see the parts of its prompt, then cat each part in its own Bash call, in order (<id>.01, then <id>.02, ...). Together the parts are one prompt: a chat history followed by a question and instructions.
2. Reply to that prompt as it asks, using only the chat history in it.
3. Save your reply to $D/answers/$RUN/<id>.txt with a quoted heredoc (cat > file <<'ANS' ... ANS).
Finish and save one id before reading the next, and never save a reply under another id.
When all ids are done, reply with just: done $B.
T
