for t in 44 45 46 latest; do echo "== $t $(skopeo inspect --raw docker://quay.io/fedora/fedora:$t | sha256sum)"; skopeo inspect --raw docker://quay.io/fedora/fedora:$t | jq -c '.manifests[]|[.platform.architecture,.digest]'; done
F=quay.io/fedora/fedora:45
podman run -d --name f $F sleep infinity
f() { echo; echo "\$ $*"; podman exec f sh -c "$*" 2>&1 | head -${N:-60}; }
f 'cat /etc/os-release; env; rpm --version; dnf --version; dnf5 --version; ls -l /usr/bin/dnf* /usr/bin/microdnf /usr/bin/yum; which perl python3 setpriv gpg sha256sum grep tr sed find ps; rpm -qa | wc -l; ls /usr/lib/sysimage/rpm /var/lib/dnf /usr/lib/sysimage/libdnf5'
f 'ls -la /etc/yum.repos.d /etc/dnf /etc/dnf/*; cat /etc/yum.repos.d/*.repo; cat /etc/dnf/dnf.conf; ls -l /etc/pki/rpm-gpg | head; dnf5 --dump-main-config | head -150'
N=200 f 'dnf5 --dump-main-config --dump-repo-config=fedora | grep -i "gpg\|metalink\|baseurl\|cache\|vars\|repos\|plugin\|weak\|excl\|varsdir\|installroot"; dnf5 --dump-variables'
f 'dnf5 repo list; dnf5 repo list --json; dnf5 repo info --all --json | head -40'
f 'dnf5 makecache --refresh; echo $?; dnf5 repo info --json fedora updates; ls -R /var/cache/libdnf5 | head -40'
f 'dnf5 repoquery --querytags'
f 'dnf5 -q repoquery --qf "%{name}|%{epoch}|%{version}|%{release}|%{arch}|%{repoid}|%{downloadsize}|%{installsize}|%{license}|%{url}|%{summary}|%{full_nevra}|%{location}|%{remote_location}\n" jq oniguruma'
f 'dnf5 --assumeno install jq; echo "exit $?"'
f 'dnf5 --assumeno --json install jq; echo "exit $?"'
f 'dnf5 -y install --store=/tmp/s jq; echo "exit $?"; ls -lR /tmp/s; cat /tmp/s/transaction.json'
f 'rpmkeys --checksig -v /tmp/s/packages/*.rpm; rpmkeys --list; rpm -qa gpg-pubkey*; rpm -qa --qf "%{NAME}|%{EPOCH}|%{VERSION}|%{RELEASE}|%{ARCH}|%{INSTALLTIME}|%{RSAHEADER:pgpsig}|%{SIGPGP:pgpsig}|%{OPENPGP}\n" | head -4'
f 'dnf5 repoquery --installed --qf "%{full_nevra}|%{reason}|%{from_repo}\n" | head -5; dnf5 repoquery --userinstalled | head'
f 'cd /tmp; dnf5 -y replay /tmp/s; echo "exit $?"; dnf5 history list; dnf5 history info last; dnf5 history info last --json'
f 'jq --version; rpm -q jq; dnf5 --assumeno remove oniguruma; echo "exit $?"; dnf5 --assumeno remove --no-autoremove jq; echo "exit $?"; dnf5 -y remove --store=/tmp/r --no-autoremove oniguruma; cat /tmp/r/transaction.json'
f 'dnf5 --assumeno remove dnf5; echo "exit $?"; dnf5 --assumeno install nosuchthing; echo "exit $?"'
f 'dnf5 --assumeno upgrade | head -70; echo "exit $?"; dnf5 -y upgrade --store=/tmp/u >/dev/null 2>&1; head -c 1500 /tmp/u/transaction.json; ls /tmp/u/packages | head'
f 'dnf5 install --help; dnf5 replay --help'
f 'dnf5 --assumeno install nano vim-enhanced | tail -50; dnf5 --assumeno install vim-default-editor --allowerasing| tail -40; dnf5 repoquery --providers-of=obsoletes 2>&1 | head -3'
K=docker.io/kalilinux/kali-rolling:latest
podman run -d --name f2 $K sleep infinity
k() { echo; echo "\$ $*"; podman exec f2 sh -c "$*" 2>&1 | head -${N:-60}; }
k 'sqv --version; sqv --help; ls -l /usr/share/keyrings /etc/apt/trusted.gpg.d; apt-get update -qq; L=/var/lib/apt/lists/http.kali.org_kali_dists_kali-rolling_InRelease; sqv --keyring /usr/share/keyrings/kali-archive-keyring.gpg --cleartext --output /tmp/o $L; echo $?; head -20 /tmp/o; sqv --keyring /usr/share/keyrings/debian-archive-keyring.gpg --cleartext --output /tmp/o2 $L; echo $?; sqv --verbose --keyring /usr/share/keyrings/kali-archive-keyring.gpg --cleartext --output /tmp/o $L'
k 'apt-get install -y -qq jq libjq-dev >/dev/null 2>&1; apt-mark hold libjq1; V=$(dpkg-query -W -f "\${Version}" libjq1); cd /tmp; mkdir -p x/DEBIAN; printf "Package: needs\nVersion: 1\nArchitecture: all\nMaintainer: x\nDescription: x\nDepends: libjq1 (>= 99)\n" > x/DEBIAN/control; dpkg-deb -b x needs.deb >/dev/null; apt-get -s -q install ./needs.deb; echo "exit $?"; apt-get -s -q remove libjq1; echo "exit $?"; apt-get -s -q install libjq1=1.7.1-6; echo "exit $?"; apt-get -s -q upgrade --with-new-pkgs; echo "exit $?"'
k 'cat /var/log/apt/history.log; curl --version | head -1; dpkg --version | head -2'
for u in http://http.kali.org/kali/dists/ http://old.kali.org/ http://archive.kali.org/ http://snapshot.kali.org/ http://archive-4.kali.org/kali/dists/ http://http.kali.org/kali/dists/kali-last-snapshot/InRelease http://snapshot.debian.org/archive/debian/20261218T000000Z/dists/trixie/InRelease http://http.kali.org/kali/dists/kali-rolling/main/binary-amd64/by-hash/SHA256/; do echo; echo "== $u"; curl -sSL -m 20 -w '%{http_code} %{url_effective}\n' $u | head -c 1500; done
