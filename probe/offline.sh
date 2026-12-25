O="-y --setopt=cacheonly=metadata --setopt=cachedir=/var/cache/libdnf5 --setopt=keepcache=1 --setopt=localpkg_gpgcheck=1"
dnf5 -y --setopt=cachedir=/var/cache/libdnf5 --refresh makecache > /dev/null 2>&1
echo "== online"; dnf5 $O install tree --store=/a > /dev/null 2>&1; ls -li /a/packages
export http_proxy=http://127.0.0.1:1 https_proxy=http://127.0.0.1:1
mkdir -p /b/packages /c/packages; ln /a/packages/* /b/packages; echo rubbish > /c/packages/$(ls /a/packages); echo more > /b/packages/other.rpm
echo "== offline with the file"; dnf5 $O install tree --store=/b 2>&1 | tail -6; ls -li /b /b/packages; cmp /a/transaction.json /b/transaction.json && echo same
echo "== offline with another"; dnf5 $O install tree --store=/c  2>&1 | tail -4; ls -li /c/packages
unset http_proxy https_proxy; echo "== online with another"; dnf5 $O install tree --store=/c  2>&1 | tail -4; cmp /a/packages/* /c/packages/* && echo same
ls -d /a/* 
