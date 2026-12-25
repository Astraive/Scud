set -x
dnf5 --version | head -3; rpm --version
dnf5 remove --help; dnf5 reinstall --help | tail -30; dnf5 do --help | head -80; dnf5 --help | grep -A60 -i 'software management'
dnf5 -y -q install rpm-build createrepo_c procps-ng >/dev/null 2>&1
mkdir -p /b /repo; cd /b
mk() { # name version requires post
cat > $1.spec <<S
Name: $1
Version: $2
Release: 1
Summary: x
License: MIT
BuildArch: noarch
$3
%description
x
%install
mkdir -p %{buildroot}/usr/share/$1; echo $2 > %{buildroot}/usr/share/$1/version; echo $2 > %{buildroot}/usr/share/$1/only-$2
%files
/usr/share/$1
%post
$4
%posttrans
echo posttrans-$1-$2 >> /posttrans
S
rpmbuild --quiet -bb --define '_topdir /b' $1.spec >/dev/null 2>&1; }
for n in pa pb pc pd; do mk $n 1 "" true; done
cp RPMS/noarch/*-1-1.noarch.rpm /repo; createrepo_c -q /repo
printf '[lab]\nname=lab\nbaseurl=file:///repo\nenabled=1\ngpgcheck=0\n' > /etc/yum.repos.d/lab.repo
D="dnf5 -y --repo=lab --setopt=keepcache=1 --setopt=localpkg_gpgcheck=0"
$D install pa pb pc pd | tail -5
mk pa 2 "" true; mk pb 2 "Requires: pa = 2" 'test -e /fast || { touch /started; sleep 100; }'; mk pc 2 "Requires: pb = 2" true; mk pe 1 "" true;  mk pd 2 "Requires: pe" true
cp RPMS/noarch/*.rpm /repo; createrepo_c -q /repo
rm -f /started; $D upgrade --refresh > /out 2>&1 & 
until test -e /started; do sleep 0.2; done; pkill -9 dnf5; pkill sleep; sleep 1
show() { rpm -qa | grep '^p[a-e]-' | sort; dnf5 --quiet history list | head -5; dnf5 --quiet history info last 2>&1 | head -40; ls /usr/share/p?; cat /posttrans; }
show; cat /out
try() { rm -rf /s; echo "=== $*"; "$@" --store=/s; echo "exit $?"; cat /s/transaction.json; echo; ls /s/packages; }
touch /fast; cp -a /usr/lib/sysimage /sysimage.kept
try $D upgrade
try $D reinstall pa
try $D reinstall pa pb pc pd
try $D remove --duplicates
try $D remove --duplicated
try $D do --action=reinstall pa pb --action=upgrade '*'
try $D distro-sync
try $D check --duplicates
try $D install pa-2-1.noarch pb-2-1.noarch pc-2-1.noarch pd-2-1.noarch
try $D check
echo ==== go; rm -rf /s; $D upgrade --store=/s; dnf5 -y --setopt=localpkg_gpgcheck=0 replay /s; show
echo ==== then reinstall;  try $D reinstall pa pb pc pd pe
dnf5 -y --setopt=localpkg_gpgcheck=0 replay /s; show
rpm -V pa pb pc pd pe
echo ==== an install that is cut off
mk pf 1 "" 'test -e /fast || { touch /started; sleep 100; }'; mk pg 1 "Requires(pre): pf" true; cp RPMS/noarch/*.rpm /repo; createrepo_c -q /repo
rm /fast /started;  $D install --refresh pg > /out 2>&1 & 
until test -e /started; do sleep 0.2; done; pkill -9 dnf5; pkill sleep; sleep 1; touch /fast
rpm -qa | grep '^p[a-g]-' | sort;  dnf5 --quiet history list | head -3
try $D install pg; try $D reinstall pf; try $D reinstall pg; try $D do --action=reinstall pf --action=install pg
rm -rf /s
dnf5 --quiet repoquery --installed --queryformat '%{name} %{reason}\n' | grep '^p[a-g] '
