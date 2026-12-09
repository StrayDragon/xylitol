#!/usr/bin/env bash
# ~keep
# Print the leading comment block of each script file as `path<TAB>summary`.
#
# Recognises `#`, `//`, `--` line-comment blocks, `/* */` blocks, and Python
# triple-quoted docstrings; stops at the first blank line or closing delimiter.
# A leading shebang is skipped. When the comment text starts with the basename
# it is de-duplicated. Files without a leading comment are omitted.
#
# Usage: scripts/file_headers.sh [paths...]
#   Default: every *.sh, *.py, *.lua, *.js, *.mjs, *.ts under the repo
#   (target/, .git/, .tools/ and node_modules/ pruned).
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

files=()
if (($#)); then
    files=("$@")
else
    while IFS= read -r -d '' f; do
        files+=("$f")
    done < <(cd "$repo" && find . \( -path ./target -o -path ./.git -o -path ./.tools -o -path ./node_modules \) -prune -o -type f \( -name '*.sh' -o -name '*.py' -o -name '*.lua' -o -name '*.js' -o -name '*.mjs' -o -name '*.ts' \) -print0)
fi

for f in "${files[@]}"; do
    awk 'NR==1&&/^#!/{next}{sub(/^[ \t]+/,"");if(!on){if($0=="")exit;if(substr($0,1,1)=="#"){m="l";p="#"}else if(substr($0,1,2)=="//"){m="l";p="//"}else if(substr($0,1,2)=="--"){m="l";p="--"}else if(substr($0,1,2)=="/*"){m="c"}else if(substr($0,1,3)=="\"\"\""||substr($0,1,3)=="\047\047\047"){m="d";q=substr($0,1,1);qq=q q q}else exit;on=1}if(m=="l"){if($0=="")exit;if(substr($0,1,length(p))!=p)exit;s=substr($0,length(p)+1);sub(/^[ \t]+/,"",s);if(s ~ /^\/+[ \t]*$/)next;sub(/^\/+[ \t]*/,"",s);if(s!="")h=h (h?" ":"") s;next}if(m=="c"){if(!op){s=$0;sub(/^\/\*[ \t]*/,"",s);op=1}else s=$0;i=index(s,"*/");if(i>0){s=substr(s,1,i-1);sub(/^[*!]+[ \t]*/,"",s);if(s!="")h=h (h?" ":"") s;exit}sub(/^[*!]+[ \t]*/,"",s);if(s=="")next;h=h (h?" ":"") s;next}if(m=="d"){if($0=="")exit;if(!op){s=substr($0,4);op=1;sub(/^[ \t]+/,"",s)}else s=$0;i=index(s,qq);if(i>0){s=substr(s,1,i-1);if(s!="")h=h (h?" ":"") s;exit}if(s!="")h=h (h?" ":"") s;next}}END{if(h!=""){b=FILENAME;sub(/^.*\//,"",b);if(index(h,b)==1){h=substr(h,length(b)+1);sub(/^[ \t]*[-:=|]+[ \t]*/,"",h)}sub(/[ \t]+$/,"",h);if(h!="")printf "%s\t%s\n",FILENAME,h}}' "$f"
done | sort
