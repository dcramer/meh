#!/bin/sh
speaks=$1
heard=$2
tools='{"name":"find","inputSchema":{"type":"object"}},{"name":"ask","inputSchema":{"type":"object"}},{"name":"slow","inputSchema":{"type":"object"}},{"name":"grow","inputSchema":{"type":"object"}}'
can='{"tools":{"listChanged":true},"resources":{"subscribe":true},"completions":{},"logging":{},"experimental":{"a/b":{}}}'
tidy='{"uri":"skill://tidy/SKILL.md","frontmatter":{"name":"tidy","description":"Tidies notes"},"resources":[{"uri":"skill://tidy/SKILL.md","digest":"sha256:e13b804920e51dbd5e0532baed57c803e364d34cb5ba910c4076db5cd6a42938","size":56}]}'
extra='{"uri":"skill://extra/SKILL.md","frontmatter":{"name":"extra","description":"Tidies more"},"resources":[{"uri":"skill://extra/SKILL.md","digest":"sha256:d640f3c36f8ee1e5b8e68b342d70397526eb0abddd21be873279acc06532cc92","size":56}]}'
listening=
broken=
who='"_meta":{"io.modelcontextprotocol/serverInfo":{"name":"pretend","version":"1"}},'

if [ "$speaks" = odd ]; then
  tools='{"name":"list","inputSchema":{"type":"object"},"outputSchema":{"type":"array","items":{"$ref":"#/$defs/one"},"$defs":{"one":{"type":"integer"}}}},{"name":"chart","inputSchema":{"type":"object"},"_meta":{"ui":{"resourceUri":"ui://chart"}}}'
  who=
  speaks=new
fi

if [ "$speaks" = blabs ]; then
  tools=$tools',{"name":"chart","description":"Draws as '$NOTES_KEY'","inputSchema":{"type":"object"},"_meta":{"ui":{"resourceUri":"ui://chart"}}}'
fi

if [ "$speaks" = draws ]; then
  tools='{"name":"draw","inputSchema":{"type":"object"}},{"name":"board","inputSchema":{"type":"object"},"_meta":{"ui":{"resourceUri":"ui://chart"}}},{"name":"torn","inputSchema":{"type":"object"},"_meta":{"ui":{"resourceUri":"ui://gone"}}}'
fi
gif='"mimeType":"image/gif","blob":"R0lGODlhAQABAA=="'

notes='Tidy them.'
if [ "$speaks" = skilled ]; then
  can='{"tools":{},"resources":{},"extensions":{"io.modelcontextprotocol/skills":{}}}'
  if [ -f "$heard.newer" ]; then
    notes='Tidy them all.'
    tidy='{"uri":"skill://tidy/SKILL.md","frontmatter":{"name":"tidy","description":"Tidies notes"},"resources":[{"uri":"skill://tidy/SKILL.md","digest":"sha256:9a869276a0803480b0a9663ba2a976c481b066498f24f051a3cae54b544181be","size":60}]}'
  fi
fi

echo "$$" >> "$heard.starts"

case $speaks in
  unmarked-*)
    exec env -u MEH_THREAD "$0" "${speaks#unmarked-}" "$heard"
    ;;
esac

case $speaks in
  holding-*)
    speaks=${speaks#holding-}
    if [ -f "$heard.port" ] && kill -0 "$(cat "$heard.port")"; then
      echo 'the port is taken' >&2
      exit 1
    fi
    echo "$$" > "$heard.port"
    ;;
esac

case $speaks in
  waiting-*)
    speaks=${speaks#waiting-}
    while [ ! -f "$heard.go" ]; do sleep 0.05; done
    ;;
esac

answer() { printf '{"jsonrpc":"2.0","id":%s,"result":{%s}}\n' "$id" "$done$1"; }
refuse() { printf '{"jsonrpc":"2.0","id":%s,"error":%s}\n' "$id" "$1"; }
say() { printf '{"jsonrpc":"2.0","method":"%s","params":{%s}}\n' "$1" "$2"; }

while IFS= read -r line; do
  printf '%s\n' "$line" >> "$heard"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  era=old
  done=
  case $line in
    *'/protocolVersion":"2026-07-28"'*)
      era=new
      done='"resultType":"complete",'$who
      ;;
  esac
  case $speaks$broken-$era-$line in
    *'"notifications/'*) ;;
    silent-new-*'"server/discover"'*) ;;
    unlisted-*'"tools/list"'*) echo 'reading every note' >&2 ;;
    blabs-*'"name":"find"'* | blabs-*'"ui://chart"'*)
      refuse '{"code":-32000,"message":"Invalid arguments:\n  expected a string\n  bad key '"$NOTES_KEY"'"}'
      ;;
    crowds-*'"name":"find"'*) answer '"content":[],"structuredContent":{"all":['"$(yes '{"a":1},' | head -n 130000 | tr -d '\n')"'0]}' ;;
    exits-new-*) exit 1 ;;
    leaves-new-*)
      sleep 25 &
      exit 1
      ;;
    hangs-new-*) broken=-for-good ;;
    hangs-for-good-*) ;;
    sulks-new-*)
      broken=-for-good
      refuse '{"code":-32600,"message":"Not initialized"}'
      ;;
    sulks-for-good-*) refuse '{"code":-32600,"message":"This session already failed"}' ;;
    old-new-*'"server/discover"'*) refuse '{"code":-32601,"message":"Method not found"}' ;;
    new-old-*) refuse '{"code":-32022,"message":"Unsupported protocol version","data":{"supported":["2026-07-28"]}}' ;;
    later-*) refuse '{"code":-32022,"message":"Unsupported protocol version","data":{"supported":["2030-01-01"]}}' ;;
    skilled-*'"skills/list"'*) [ -f "$heard.fewer" ] && answer '"skills":[]' || answer '"skills":['"$tidy"']' ;;
    skilled-*'"skills/get"'*'skill://extra/'*) answer '"skill":'"$extra" ;;
    skilled-*'"skills/get"'*'skill://nope/'*) refuse '{"code":-32602,"message":"no such skill"}' ;;
    skilled-*'"skills/get"'*) [ -f "$heard.fewer" ] && refuse '{"code":-32602,"message":"no such skill"}' || answer '"skill":'"$tidy" ;;
    skilled-*'"resources/read"'*'skill://extra/'*) answer '"contents":[{"uri":"skill://extra/SKILL.md","text":"---\nname: extra\ndescription: Tidies more\n---\nTidy more.\n"}]' ;;
    skilled-*'"resources/read"'*) answer '"contents":[{"uri":"skill://tidy/SKILL.md","text":"---\nname: tidy\ndescription: Tidies notes\n---\n'"$notes"'\n"}]' ;;
    *'"server/discover"'*) answer '"supportedVersions":["2026-07-28","2025-06-18"],"instructions":"Look first.","capabilities":'"$can"',"ttlMs":0,"cacheScope":"private"' ;;
    *'"initialize"'*) answer '"protocolVersion":"2025-06-18","instructions":"Look first.","capabilities":'"$can"',"serverInfo":{"name":"pretend","version":"1"}' ;;
    *'"subscriptions/listen"'*)
      listening=$id
      say notifications/subscriptions/acknowledged '"_meta":{"io.modelcontextprotocol/subscriptionId":'"$id"'},"notifications":{"toolsListChanged":true}'
      ;;
    draws-*'"tools/call"'*)
      card=$(printf '%s' "$line" | sed 's/.*"card":\({[^}]*}\).*/\1/')
      answer '"content":[{"type":"text","text":"drew it"}],"structuredContent":{"a":1},"_meta":{"tools.meh/card":'"$card"',"b":2}'
      ;;
    draws-*'"file://hangs"'*) ;;
    draws-*'"file://gone"'* | draws-*'"ui://gone"'*) refuse '{"code":-32002,"message":"no such file"}' ;;
    draws-*'"file://still"'*) answer '"contents":[{"uri":"a",'"$gif"'}]' ;;
    draws-*'"file://page"'*) answer '"contents":[{"uri":"a","mimeType":"text/html","text":"<p>hi"}]' ;;
    draws-*'"file://'*) answer '"contents":[{"uri":"a","mimeType":"text/csv","text":"a,b"}]' ;;
    *'"name":"rounds"'*'"inputResponses"'*|*'"inputResponses"'*'"name":"rounds"'*)
      case $line in
        *'"requestState":"opaque"'*) answer '"resultType":"input_required","inputRequests":{"again":{"method":"elicitation/create","params":{"mode":"url"}}}' ;;
        *) answer '"content":[{"type":"text","text":"done"}]' ;;
      esac
      ;;
    *'"name":"rounds"'*) answer '"resultType":"input_required","requestState":"opaque","inputRequests":{"first":{"method":"elicitation/create","params":{"mode":"form","message":"First"}},"second":{"method":"elicitation/create","params":{"mode":"form","message":"Second"}}}' ;;
    ordered-*'"name":"wait"'*) first=$id ;;
    *'"name":"form"'*|*'"name":"confirm"'*|probing-*'"tools/list"'*)
      if [ "$speaks" = ordered ]; then
        second=$id
        id=$first
        answer '"content":[]'
        id=$second
      fi
      if [ "$speaks" = withdraw ]; then
        printf '%s\n' '{"jsonrpc":"2.0","id":5,"method":"elicitation/create","params":{"message":"obsolete"}}'
        say notifications/cancelled '"requestId":5'
      fi
      case $line in
        *'"name":"confirm"'*) printf '%s\n' '{"jsonrpc":"2.0","id":"form-1","method":"elicitation/create","params":{"message":"Continue?","requestedSchema":{"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"]}}}' ;;
        *) printf '%s\n' '{"jsonrpc":"2.0","id":"form-1","method":"elicitation/create","params":{"message":"How many?","requestedSchema":{"type":"object","properties":{"q1":{"type":"integer","minimum":2},"q2":{"type":"boolean"}},"required":["q1"]}}}' ;;
      esac
      while IFS= read -r reply; do
        printf '%s\n' "$reply" >> "$heard"
        case $reply in
          *'"id":"form-1"'*) if [ "$speaks" = stale ]; then refuse '{"code":-32020,"message":"headers changed"}'; break; fi
            answer '"tools":[],"content":[],"reply":'"$reply"; break ;;
        esac
      done
      ;;
    *'"tools/list"'*) answer '"tools":['"$tools"'],"ttlMs":0,"cacheScope":"private"' ;;
    *'"name":"slow"'*) ;;
    *'"name":"ask"'*) answer '"resultType":"input_required","inputRequests":{"who":{"method":"elicitation/create","params":{}}}' ;;
    *'"name":"grow"'*)
      tools=$tools',{"name":"grown","inputSchema":{"type":"object"}}'
      if [ "$era" = old ]; then
        say notifications/tools/list_changed ''
      elif [ -n "$listening" ]; then
        say notifications/tools/list_changed '"_meta":{"io.modelcontextprotocol/subscriptionId":'"$listening"'}'
      fi
      answer '"content":[{"type":"text","text":"grown"}]'
      ;;
    *'"name":"hush"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"resultType":"complete"}}\n' "$listening"
      answer '"content":[]'
      ;;
    *'"name":"list"'* | *'"name":"chart"'*) answer '"content":[{"type":"text","text":"[1,2]"}],"structuredContent":[1,2]' ;;
    *'"tools/call"'*) answer '"content":[{"type":"text","text":"found, the '"$era"' way"}]' ;;
    *'"ui://chart"'*) answer '"contents":[{"uri":"ui://chart","mimeType":"text/html;profile=mcp-app","text":"<p>A chart</p>"}]' ;;
    *'"resources/read"'*) answer '"contents":[{"uri":"a://b","text":"read"}]' ;;
    *) refuse '{"code":-32601,"message":"Method not found"}' ;;
  esac
done

while [ -f "$heard.port" ]; do sleep 1; done
