#!/usr/bin/env bash
# Installs the app on a rooted TV, opens it and shows its log. Runs on any computer that reaches the TV
# and can log in to it as root with an SSH key, including Windows with Git Bash:
#   deploy.sh <TV's address> <version> [tour|"guide tour"|public]            a release, such as 0.1.0
#   deploy.sh <TV's address> <commit> <sha256> [tour|"guide tour"|public]    a test build
# tools/publish-test-build.sh prints a test build's commit and checksum.
# With "tour", the app changes channel by itself in different ways and times them. "guide tour" goes
# through the channel list and guide. "public" is a tour of public test streams, leaving your playlists
# alone.
# If there's a playlists.txt beside it, that goes to the TV too, one playlist a line: "name = M3U link" or
# "name = server username password", either with links to guides after it if the provider's own isn't the
# one to use. The app adds or changes those when the file has changed. They're removed on the TV.
# Without one, channels.txt can list single channels: "name = address". Keep both out of git, as they
# hold logins.
set -euo pipefail
tv=$1
if [[ $2 == *.* ]]; then
    address=https://github.com/harborsyntax/tellycine/releases/download/webos-v$2/tellycine-webos-v$2.ipk
    sha256=$(curl -fsSL "$address.sha256" | cut -d" " -f1)
    shift 2
else
    address=https://raw.githubusercontent.com/harborsyntax/tellycine/$2/tellycine.ipk
    sha256=$3
    shift 3
fi
params=${1:+,\"params\":{\"$1\":true\}}
id=io.github.harborsyntax.tellycine
folder=/media/developer/apps/usr/palm/applications/$id

curl -fsSL -o tellycine.ipk "$address"
echo "$sha256 *tellycine.ipk" | sha256sum -c -

connect() { ssh -q -o BatchMode=yes -o ConnectTimeout=8 "$@"; }
connect "root@$tv" 'cat > /tmp/tellycine.ipk' < tellycine.ipk

# The TV's luna-send says nothing without a terminal (-tt), and the package has to stay until the
# install is over.
connect -tt "root@$tv" "
    luna-send-pub -i luna://com.webos.appInstallService/dev/install \
        '{\"id\":\"com.ares.defaultName\",\"ipkUrl\":\"/tmp/tellycine.ipk\",\"subscribe\":true}' < /dev/tty > /tmp/tellycine.txt &
    n=0
    until grep -qE '\"state\":\"(installed|install failed)\"' /tmp/tellycine.txt || [ \$n = 60 ]; do n=\$((n + 1)); sleep 1; done
    kill \$! 2> /dev/null
    grep -oE '\"(state|reason)\":\"[^\"]*\"' /tmp/tellycine.txt | tail -n 2
    ok=\$(grep -c '\"state\":\"installed\"' /tmp/tellycine.txt)
    rm -f /tmp/tellycine.ipk /tmp/tellycine.txt
    [ \$ok != 0 ]
" < /dev/null

for file in playlists.txt channels.txt; do
    if [ -f "$file" ]; then
        connect "root@$tv" "cat > $folder/$file" < "$file"
    fi
done

connect -tt "root@$tv" "
    luna-send -w 8000 -n 1 luna://com.webos.applicationManager/launch '{\"id\":\"$id\"$params}'
    sleep 10
    cat $folder/tellycine.log
" < /dev/null
