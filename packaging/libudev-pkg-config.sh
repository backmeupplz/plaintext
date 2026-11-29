#!/bin/sh
# Stands in for pkg-config in the static Linux release build (PKG_CONFIG_<target>), where hidapi, under the CLI's
# security keys, asks it how to link libudev: the answer is the libudev-zero that release.yml built in $LIBUDEV_DIR.
# A stand-in rather than the real tool, which the build image may lack, so nothing unpinned joins the build.
set -eu
case " $* " in
  *" libudev "*) ;;
  *) echo "libudev-pkg-config.sh only knows libudev, not: $*" >&2; exit 1 ;;
esac
case " $* " in
  *" --modversion "*) echo 251 ;; # the libudev version libudev-zero stands in for
  *) echo "-L$LIBUDEV_DIR/lib -ludev" ;;
esac
