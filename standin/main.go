// A stand-in with the photo library's command line and addresses, for the test only.
package main

import ("flag"; "fmt"; "net/http")

func main() {
	port := flag.Int("port", 47831, "")
	flag.Bool("no-open", false, "")
	flag.Parse()
	http.HandleFunc("/api/hello", func(w http.ResponseWriter, r *http.Request) { fmt.Fprint(w, "\"khoanh\"\n") })
	http.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		fmt.Fprint(w, "<title>Kho Ảnh</title><body style='background:#c2410c;color:#fff;font:40px sans-serif;border:12px solid #0a0'>Stand-in page")
	})
	http.ListenAndServe(fmt.Sprintf("127.0.0.1:%d", *port), nil)
}
