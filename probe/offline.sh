O="-y --setopt=cacheonly=metadata --setopt=cachedir=/var/cache/libdnf5 --setopt=keepcache=1 --setopt=localpkg_gpgcheck=1"
dnf5 -y --setopt=cachedir=/var/cache/libdnf5 --refresh makecache > /dev/null 2>&1
echo "== online"; dnf5 $O install tree --store=/a 2>&1 | tail -15
find /a /var/cache/libdnf5 -name '*.rpm' -exec ls -l {} +
export http_proxy=http://127.0.0.1:1 https_proxy=http://127.0.0.1:1
echo "== offline"; dnf5 $O install tree --store=/b; echo "exit $?"
echo "== offline, second"; dnf5 $O --setopt=cacheonly=all install tree --store=/c; echo "exit $?"
find /b /c -type f
echo "== not there"; dnf5 $O install emacs-nw --store=/d; echo "exit $?"
echo "== refresh"; dnf5 -y --setopt=cachedir=/var/cache/libdnf5 --refresh makecache; echo "exit $?"
echo "== offline after that"; dnf5 $O install tree --store=/e; echo "exit $?"
