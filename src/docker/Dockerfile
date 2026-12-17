# The api is one static binary, built before this by the Rust cross build
# layer and put in each platform's build context, and the two schemas it
# holds its config and each report to, which the same layer puts beside it.
# There is nothing else in the image: no shell, no libraries, no package
# manager.
FROM scratch

COPY dashboard-kaptain-api /dashboard-kaptain-api
COPY schemas/ /schemas/

# A number, not a name: there is no passwd file here to look a name up in,
# and a pod's runAsNonRoot needs a numeric user that is not 0.
USER 65534:65534

ENTRYPOINT ["/dashboard-kaptain-api"]
